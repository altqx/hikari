use crate::harness_files::HarnessFiles;
use crate::i18n::PluginCatalog;
use crate::wit::hikari::plugin::types::{ApiError, Tier};
use crate::{
    DEFAULT_MEMORY_CAP_BYTES, HostCallbacks, HostError, PluginInstance, PluginPermissions,
    SharedEngine,
};
use hikari_plugin_protocol::manifest::{MANIFEST_NAME, TrustTier, parse_manifest};
use serde::Serialize;
use serde_json::{Value, json};
use std::collections::{HashMap, VecDeque};
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::thread;
use std::time::Duration;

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

#[derive(Clone, Debug)]
pub struct AssLine {
    pub id: u64,
    pub comment: bool,
    pub layer: i32,
    pub start_ms: i64,
    pub end_ms: i64,
    pub style: String,
    pub actor: String,
    pub margin_l: i32,
    pub margin_r: i32,
    pub margin_v: i32,
    pub effect: String,
    pub text: String,
}

#[derive(Clone, Debug)]
pub struct AssDocument {
    pub id: u64,
    pub revision: u64,
    pub header_lines: Vec<String>,
    pub styles: Vec<(String, String)>,
    pub lines: Vec<AssLine>,
    pub selection: Vec<u64>,
    pub problems: Vec<Value>,
    pub marks: Vec<Value>,
}

impl AssDocument {
    pub fn parse_ass(id: u64, content: &str) -> Self {
        let mut header_lines = Vec::new();
        let mut styles = Vec::new();
        let mut lines = Vec::new();
        let mut in_events = false;
        let mut in_styles = false;
        let mut next_line_id = 1u64;

        for raw_line in content.lines() {
            let line = raw_line.trim_end_matches('\r');
            if line.starts_with('[') && line.ends_with(']') {
                in_events = line.eq_ignore_ascii_case("[Events]");
                in_styles = line.eq_ignore_ascii_case("[V4+ Styles]");
                header_lines.push(line.to_owned());
                continue;
            }
            if in_styles && let Some(rest) = line.strip_prefix("Style:") {
                let parts: Vec<&str> = rest.split(',').collect();
                if parts.len() >= 2 {
                    styles.push((parts[0].trim().to_owned(), parts[1].trim().to_owned()));
                }
                header_lines.push(line.to_owned());
                continue;
            }
            if in_events && (line.starts_with("Dialogue:") || line.starts_with("Comment:")) {
                let comment = line.starts_with("Comment:");
                let rest = line.split_once(':').map_or("", |(_, r)| r).trim_start();
                let parts: Vec<&str> = rest.splitn(10, ',').collect();
                if parts.len() == 10 {
                    lines.push(AssLine {
                        id: next_line_id,
                        comment,
                        layer: parts[0].trim().parse().unwrap_or(0),
                        start_ms: parse_ass_time(parts[1].trim()),
                        end_ms: parse_ass_time(parts[2].trim()),
                        style: parts[3].trim().to_owned(),
                        actor: parts[4].trim().to_owned(),
                        margin_l: parts[5].trim().parse().unwrap_or(0),
                        margin_r: parts[6].trim().parse().unwrap_or(0),
                        margin_v: parts[7].trim().parse().unwrap_or(0),
                        effect: parts[8].trim().to_owned(),
                        text: parts[9].to_owned(),
                    });
                    next_line_id += 1;
                }
                continue;
            }
            header_lines.push(line.to_owned());
        }

        if styles.is_empty() {
            styles.push(("Default".into(), "Arial".into()));
        }

        Self {
            id,
            revision: 1,
            header_lines,
            styles,
            lines,
            selection: Vec::new(),
            problems: Vec::new(),
            marks: Vec::new(),
        }
    }

    pub fn serialize_ass(&self) -> String {
        let mut out = String::new();
        for h in &self.header_lines {
            out.push_str(h);
            out.push('\n');
        }
        for line in &self.lines {
            let kind = if line.comment { "Comment" } else { "Dialogue" };
            out.push_str(&format!(
                "{kind}: {},{},{},{},{},{},{},{},{},{}\n",
                line.layer,
                format_ass_time(line.start_ms),
                format_ass_time(line.end_ms),
                line.style,
                line.actor,
                line.margin_l,
                line.margin_r,
                line.margin_v,
                line.effect,
                line.text
            ));
        }
        out
    }

    pub fn snapshot_json(&self) -> Value {
        let lines: Vec<Value> = self
            .lines
            .iter()
            .map(|l| {
                json!({
                    "id": l.id,
                    "comment": l.comment,
                    "layer": l.layer,
                    "start": l.start_ms,
                    "end": l.end_ms,
                    "style": l.style,
                    "actor": l.actor,
                    "effect": l.effect,
                    "text": l.text,
                })
            })
            .collect();
        json!({
            "document": self.id,
            "revision": self.revision,
            "lines": lines,
        })
    }
}

fn parse_ass_time(s: &str) -> i64 {
    let mut parts = s.split(':');
    let h: i64 = parts.next().and_then(|v| v.parse().ok()).unwrap_or(0);
    let m: i64 = parts.next().and_then(|v| v.parse().ok()).unwrap_or(0);
    let sec_part = parts.next().unwrap_or("0");
    let (sec_s, cs_s) = sec_part.split_once('.').unwrap_or((sec_part, "0"));
    let sec: i64 = sec_s.parse().unwrap_or(0);
    let cs: i64 = cs_s.parse().unwrap_or(0);
    (((h * 60 + m) * 60 + sec) * 1000) + cs * 10
}

fn format_ass_time(ms: i64) -> String {
    let total_cs = ms.max(0) / 10;
    let cs = total_cs % 100;
    let total_s = total_cs / 100;
    let s = total_s % 60;
    let total_m = total_s / 60;
    let m = total_m % 60;
    let h = total_m / 60;
    format!("{h}:{m:02}:{s:02}.{cs:02}")
}

#[derive(Default)]
pub struct HarnessState {
    pub doc: Option<AssDocument>,
    pub settings: HashMap<String, String>,
    pub answers: VecDeque<Value>,
    pub files: Option<HarnessFiles>,
}

impl HarnessState {
    pub fn api_call(&mut self, operation: &str, params_json: &str) -> Result<String, ApiError> {
        let params: Value = serde_json::from_str(params_json).unwrap_or(Value::Null);
        if HarnessFiles::serves(operation)
            && let Some(files) = self.files.as_mut()
        {
            return files
                .api_call(operation, &params)
                .map(|v| v.to_string())
                .map_err(|e| ApiError {
                    code: e.code,
                    message: e.message,
                    data_json: (!e.data.is_null()).then(|| e.data.to_string()),
                });
        }
        let doc = self.doc.as_mut().ok_or_else(|| ApiError {
            code: "no_document".into(),
            message: "no active document".into(),
            data_json: None,
        })?;
        match operation {
            "documents.list" => Ok(json!({
                "documents": [{ "document": doc.id, "revision": doc.revision }]
            })
            .to_string()),
            "styles.list" => {
                let styles: Vec<Value> = doc
                    .styles
                    .iter()
                    .map(|(name, fontname)| json!({ "name": name, "fontname": fontname }))
                    .collect();
                Ok(json!({ "styles": styles }).to_string())
            }
            "lines.list" => {
                let offset = params.get("offset").and_then(Value::as_u64).unwrap_or(0) as usize;
                let limit = params.get("limit").and_then(Value::as_u64).unwrap_or(5_000) as usize;
                let slice: Vec<Value> = doc
                    .lines
                    .iter()
                    .skip(offset)
                    .take(limit)
                    .map(|l| {
                        json!({
                            "id": l.id,
                            "comment": l.comment,
                            "layer": l.layer,
                            "start": l.start_ms,
                            "end": l.end_ms,
                            "style": l.style,
                            "actor": l.actor,
                            "effect": l.effect,
                            "text": l.text,
                        })
                    })
                    .collect();
                Ok(json!({
                    "document": doc.id,
                    "revision": doc.revision,
                    "total": doc.lines.len(),
                    "lines": slice,
                })
                .to_string())
            }
            "document.apply" => {
                let rev = params.get("revision").and_then(Value::as_u64).unwrap_or(0);
                if rev != doc.revision {
                    return Err(ApiError {
                        code: "stale_revision".into(),
                        message: format!("expected revision {}, got {rev}", doc.revision),
                        data_json: None,
                    });
                }
                let edits = params
                    .get("edits")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                let mut changed = false;
                for edit in edits {
                    if edit.get("op").and_then(Value::as_str) == Some("set_line")
                        && let Some(line_id) = edit.get("line").and_then(Value::as_u64)
                        && let Some(fields) = edit.get("fields").and_then(Value::as_object)
                        && let Some(line) = doc.lines.iter_mut().find(|l| l.id == line_id)
                    {
                        if let Some(t) = fields.get("text").and_then(Value::as_str) {
                            line.text = t.to_owned();
                            changed = true;
                        }
                        if let Some(s) = fields.get("style").and_then(Value::as_str) {
                            line.style = s.to_owned();
                            changed = true;
                        }
                        if let Some(a) = fields.get("actor").and_then(Value::as_str) {
                            line.actor = a.to_owned();
                            changed = true;
                        }
                        if let Some(c) = fields.get("comment").and_then(Value::as_bool) {
                            line.comment = c;
                            changed = true;
                        }
                    }
                }
                if changed {
                    doc.revision += 1;
                }
                Ok(json!({ "revision": doc.revision }).to_string())
            }
            "selection.get" => Ok(json!({ "lines": doc.selection }).to_string()),
            "selection.set" => {
                if let Some(arr) = params.get("lines").and_then(Value::as_array) {
                    doc.selection = arr.iter().filter_map(Value::as_u64).collect();
                }
                Ok(json!({ "ok": true }).to_string())
            }
            "problems.set" => {
                doc.problems = params
                    .get("problems")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                Ok(json!({ "ok": true }).to_string())
            }
            "problems.clear" => {
                doc.problems.clear();
                Ok(json!({ "ok": true }).to_string())
            }
            "problems.list" => Ok(json!({ "problems": doc.problems }).to_string()),
            "marks.set" => {
                doc.marks = params
                    .get("marks")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                Ok(json!({ "ok": true }).to_string())
            }
            "marks.clear" => {
                doc.marks.clear();
                Ok(json!({ "ok": true }).to_string())
            }
            "marks.list" => Ok(json!({ "marks": doc.marks }).to_string()),
            other => Err(ApiError {
                code: "not_found".into(),
                message: format!("unknown operation: {other}"),
                data_json: None,
            }),
        }
    }

    pub fn take_input_box_answer(&mut self) -> Result<String, String> {
        let Some(ans) = self.answers.pop_front() else {
            return Err("an input box opened with no answer step before it".into());
        };
        let text = ans
            .get("text")
            .ok_or_else(|| "answer step for input box has no text".to_owned())?;
        Ok(text.to_string())
    }

    pub fn take_quick_pick_answer(&mut self) -> Result<String, String> {
        let Some(ans) = self.answers.pop_front() else {
            return Err("a quick pick opened with no answer step before it".into());
        };
        let pick = ans
            .get("pick")
            .ok_or_else(|| "answer step for quick pick has no pick".to_owned())?;
        Ok(pick.to_string())
    }
}

struct HarnessCallbacks {
    state: Arc<Mutex<HarnessState>>,
}

impl HostCallbacks for HarnessCallbacks {
    fn api_call(&mut self, operation: &str, params_json: &str) -> Result<String, ApiError> {
        self.state.lock().unwrap().api_call(operation, params_json)
    }

    fn setting_get(&mut self, id: &str) -> Option<String> {
        self.state.lock().unwrap().settings.get(id).cloned()
    }

    fn setting_set(&mut self, id: &str, value_json: &str) -> Result<(), String> {
        self.state
            .lock()
            .unwrap()
            .settings
            .insert(id.to_owned(), value_json.to_owned());
        Ok(())
    }

    fn input_box(&mut self, _spec_json: &str) -> Result<String, String> {
        self.state.lock().unwrap().take_input_box_answer()
    }

    fn quick_pick(&mut self, _spec_json: &str) -> Result<String, String> {
        self.state.lock().unwrap().take_quick_pick_answer()
    }

    fn notify(&mut self, _level: crate::LogLevel, _toast: bool, text: &str) {
        eprintln!("notice: {text}");
    }

    fn files_call(&mut self, operation: &str, params_json: &str) -> Result<String, String> {
        let params: Value = serde_json::from_str(params_json).unwrap_or(Value::Null);
        let mut state = self.state.lock().unwrap();
        match (operation, state.files.as_mut()) {
            ("files.open", Some(files)) => files.open(&params).map(|v| v.to_string()),
            _ => Err(format!("{operation} isn't served in tests")),
        }
    }
}

pub trait HarnessTarget {
    fn run_command(
        &mut self,
        id: &str,
        args_json: &str,
        timeout_ms: u64,
    ) -> Result<String, HostError>;
    fn on_event(
        &mut self,
        name: &str,
        payload_json: &str,
        timeout_ms: u64,
    ) -> Result<(), HostError>;
    fn provide_completion(
        &mut self,
        request_json: &str,
        timeout_ms: u64,
    ) -> Result<Option<String>, HostError>;
    fn provide_hover(
        &mut self,
        request_json: &str,
        timeout_ms: u64,
    ) -> Result<Option<String>, HostError>;
    fn export_format(
        &mut self,
        id: &str,
        snapshot_json: &str,
        options_json: &str,
        timeout_ms: u64,
    ) -> Result<Vec<u8>, HostError>;
    fn import_format(
        &mut self,
        id: &str,
        bytes: &[u8],
        filename: &str,
        timeout_ms: u64,
    ) -> Result<String, HostError>;
}

pub struct WasmHarnessTarget {
    engine: SharedEngine,
    instance: PluginInstance,
}

impl WasmHarnessTarget {
    fn with_timeout<T>(
        &mut self,
        timeout_ms: u64,
        f: impl FnOnce(&mut PluginInstance) -> Result<T, HostError>,
    ) -> Result<T, HostError> {
        if timeout_ms == 0 {
            return f(&mut self.instance);
        }
        let done = Arc::new(AtomicBool::new(false));
        let done_watch = Arc::clone(&done);
        let engine = self.engine.clone();
        let watchdog = thread::spawn(move || {
            let deadline = Duration::from_millis(timeout_ms);
            let step = Duration::from_millis(10);
            let mut waited = Duration::ZERO;
            while waited < deadline {
                if done_watch.load(Ordering::Relaxed) {
                    return;
                }
                let sleep_for = (deadline - waited).min(step);
                thread::sleep(sleep_for);
                waited += sleep_for;
            }
            if !done_watch.load(Ordering::Relaxed) {
                engine.increment_epoch();
            }
        });
        let res = f(&mut self.instance);
        done.store(true, Ordering::Relaxed);
        let _ = watchdog.join();
        res
    }
}

impl HarnessTarget for WasmHarnessTarget {
    fn run_command(
        &mut self,
        id: &str,
        args_json: &str,
        timeout_ms: u64,
    ) -> Result<String, HostError> {
        self.with_timeout(timeout_ms, |inst| inst.run_command(id, args_json, "{}"))
    }

    fn on_event(
        &mut self,
        name: &str,
        payload_json: &str,
        timeout_ms: u64,
    ) -> Result<(), HostError> {
        self.with_timeout(timeout_ms, |inst| inst.on_event(name, payload_json))
    }

    fn provide_completion(
        &mut self,
        request_json: &str,
        timeout_ms: u64,
    ) -> Result<Option<String>, HostError> {
        self.with_timeout(timeout_ms, |inst| inst.provide_completion(request_json))
    }

    fn provide_hover(
        &mut self,
        request_json: &str,
        timeout_ms: u64,
    ) -> Result<Option<String>, HostError> {
        self.with_timeout(timeout_ms, |inst| inst.provide_hover(request_json))
    }

    fn export_format(
        &mut self,
        id: &str,
        snapshot_json: &str,
        options_json: &str,
        timeout_ms: u64,
    ) -> Result<Vec<u8>, HostError> {
        self.with_timeout(timeout_ms, |inst| {
            inst.export_format(id, snapshot_json, options_json)
        })
    }

    fn import_format(
        &mut self,
        id: &str,
        bytes: &[u8],
        filename: &str,
        timeout_ms: u64,
    ) -> Result<String, HostError> {
        self.with_timeout(timeout_ms, |inst| inst.import_format(id, bytes, filename))
    }
}

#[derive(Clone, Debug, Serialize)]
pub struct StepFailure {
    pub line: usize,
    pub step: String,
    pub detail: String,
}

#[derive(Clone, Debug, Serialize)]
pub struct HarnessReport {
    pub ok: bool,
    pub plugin: String,
    pub name: String,
    pub version: String,
    pub steps: usize,
    pub failed: Vec<StepFailure>,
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
    "expectFile",
    "grant",
];

fn step_kind(obj: &serde_json::Map<String, Value>) -> Option<&'static str> {
    VALID_STEP_KEYS
        .iter()
        .copied()
        .find(|&k| obj.contains_key(k))
}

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
                let at = if pointer.is_empty() { "/" } else { pointer };
                return Some(format!(
                    "{at}: {} items, expected {}",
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
        _ => {
            let at = if pointer.is_empty() { "/" } else { pointer };
            Some(format!("{at}: {actual}, expected {expected}"))
        }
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
        let a = act_lines.get(i).copied().unwrap_or("<EOF>");
        let e = exp_lines.get(i).copied().unwrap_or("<EOF>");
        if a != e {
            return Some((i + 1, a.to_owned(), e.to_owned()));
        }
    }
    None
}

fn format_host_err(err: HostError, timeout_ms: u64) -> String {
    match err {
        HostError::Stopped => format!("timed out after {timeout_ms} ms"),
        HostError::Plugin(msg) => msg,
        other => other.to_string(),
    }
}

struct ParsedStep {
    line: usize,
    kind: &'static str,
    obj: serde_json::Map<String, Value>,
}

fn parse_script_steps(script_name: &str, script_raw: &str) -> Result<Vec<ParsedStep>, String> {
    let mut steps = Vec::new();
    for (idx, raw) in script_raw.lines().enumerate() {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        let line_no = idx + 1;
        let val: Value = serde_json::from_str(trimmed)
            .map_err(|e| format!("{script_name}:{line_no}: invalid JSON: {e}"))?;
        let Some(obj) = val.as_object() else {
            return Err(format!(
                "{script_name}:{line_no}: step must be a JSON object"
            ));
        };
        let Some(kind) = step_kind(obj) else {
            return Err(format!(
                "{script_name}:{line_no}: a step needs one of run, event, call, answer, complete, hover, export, import, setting, select, expectDocument, expectFile, grant"
            ));
        };
        steps.push(ParsedStep {
            line: line_no,
            kind,
            obj: obj.clone(),
        });
    }
    Ok(steps)
}

pub struct PluginTestMeta<'a> {
    pub id: &'a str,
    pub name: &'a str,
    pub version: &'a str,
}

pub fn run_plugin_tests_with_target(
    meta: PluginTestMeta<'_>,
    script_path: &Path,
    step_timeout_ms: u64,
    json_mode: bool,
    shared: Arc<Mutex<HarnessState>>,
    target: &mut dyn HarnessTarget,
    out: &mut dyn Write,
) -> i32 {
    let script_name = script_path
        .file_name()
        .and_then(|n| n.to_str())
        .unwrap_or("tests.jsonl");
    let script_raw = match std::fs::read_to_string(script_path) {
        Ok(s) => s,
        Err(e) => {
            let _ = writeln!(
                out,
                "hikarisub --test-plugin: could not read {}: {e}",
                script_path.display()
            );
            return 2;
        }
    };
    let steps = match parse_script_steps(script_name, &script_raw) {
        Ok(s) => s,
        Err(e) => {
            let _ = writeln!(out, "{e}");
            return 2;
        }
    };
    let fixture_dir = script_path.parent().unwrap_or_else(|| Path::new("."));
    let mut failed: Vec<StepFailure> = Vec::new();

    for step in &steps {
        let mut fail = |detail: String| {
            failed.push(StepFailure {
                line: step.line,
                step: step.kind.to_owned(),
                detail,
            });
        };
        match step.kind {
            "answer" => {
                let ans = step.obj.get("answer").cloned().unwrap_or(Value::Null);
                shared.lock().unwrap().answers.push_back(ans);
            }
            "setting" => {
                if let Some(id) = step.obj.get("setting").and_then(Value::as_str) {
                    let val = step.obj.get("value").cloned().unwrap_or(Value::Null);
                    shared
                        .lock()
                        .unwrap()
                        .settings
                        .insert(id.to_owned(), val.to_string());
                }
            }
            "grant" => {
                let permission = step.obj.get("grant").and_then(Value::as_str).unwrap_or("");
                let folder = step.obj.get("folder").and_then(Value::as_str).unwrap_or("");
                let writable = step
                    .obj
                    .get("writable")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                match shared.lock().unwrap().files.as_mut() {
                    Some(files) => files.grant(permission, &fixture_dir.join(folder), writable),
                    None => fail("the plugin asks for no programs or files".to_owned()),
                }
            }
            "select" => {
                if let Some(arr) = step.obj.get("select").and_then(Value::as_array)
                    && let Some(doc) = shared.lock().unwrap().doc.as_mut()
                {
                    doc.selection = arr.iter().filter_map(Value::as_u64).collect();
                }
            }
            "run" => {
                let id = step.obj.get("run").and_then(Value::as_str).unwrap_or("");
                let args = step
                    .obj
                    .get("args")
                    .map_or_else(|| "{}".to_owned(), Value::to_string);
                match target.run_command(id, &args, step_timeout_ms) {
                    Ok(raw) => {
                        if let Some(expected) = step.obj.get("expect") {
                            let actual: Value =
                                serde_json::from_str(&raw).unwrap_or(Value::String(raw));
                            if let Some(diff) = first_json_mismatch(expected, &actual, "") {
                                fail(diff);
                            }
                        }
                    }
                    Err(e) => fail(format_host_err(e, step_timeout_ms)),
                }
            }
            "event" => {
                let name = step.obj.get("event").and_then(Value::as_str).unwrap_or("");
                let data = step
                    .obj
                    .get("data")
                    .map_or_else(|| "{}".to_owned(), Value::to_string);
                if let Err(e) = target.on_event(name, &data, step_timeout_ms) {
                    fail(format_host_err(e, step_timeout_ms));
                }
            }
            "call" => {
                let op = step.obj.get("call").and_then(Value::as_str).unwrap_or("");
                let params = step
                    .obj
                    .get("params")
                    .map_or_else(|| "{}".to_owned(), Value::to_string);
                match shared.lock().unwrap().api_call(op, &params) {
                    Ok(raw) => {
                        if let Some(expected) = step.obj.get("expect") {
                            let actual: Value =
                                serde_json::from_str(&raw).unwrap_or(Value::String(raw));
                            if let Some(diff) = first_json_mismatch(expected, &actual, "") {
                                fail(diff);
                            }
                        }
                    }
                    Err(e) => fail(format!("{}: {}", e.code, e.message)),
                }
            }
            "complete" => {
                let req = step
                    .obj
                    .get("complete")
                    .map_or_else(|| "{}".to_owned(), Value::to_string);
                match target.provide_completion(&req, step_timeout_ms) {
                    Ok(opt) => {
                        if let Some(expected) = step.obj.get("expect") {
                            let actual: Value = match opt {
                                Some(s) => serde_json::from_str(&s).unwrap_or(Value::String(s)),
                                None => Value::Null,
                            };
                            if let Some(diff) = first_json_mismatch(expected, &actual, "") {
                                fail(diff);
                            }
                        }
                    }
                    Err(e) => fail(format_host_err(e, step_timeout_ms)),
                }
            }
            "hover" => {
                let req = step
                    .obj
                    .get("hover")
                    .map_or_else(|| "{}".to_owned(), Value::to_string);
                match target.provide_hover(&req, step_timeout_ms) {
                    Ok(opt) => {
                        if let Some(expected) = step.obj.get("expect") {
                            let actual: Value = match opt {
                                Some(s) => serde_json::from_str(&s).unwrap_or(Value::String(s)),
                                None => Value::Null,
                            };
                            if let Some(diff) = first_json_mismatch(expected, &actual, "") {
                                fail(diff);
                            }
                        }
                    }
                    Err(e) => fail(format_host_err(e, step_timeout_ms)),
                }
            }
            "export" => {
                let id = step.obj.get("export").and_then(Value::as_str).unwrap_or("");
                let snap = shared
                    .lock()
                    .unwrap()
                    .doc
                    .as_ref()
                    .map_or_else(|| json!({}), AssDocument::snapshot_json)
                    .to_string();
                let opts = step
                    .obj
                    .get("options")
                    .map_or_else(|| "{}".to_owned(), Value::to_string);
                match target.export_format(id, &snap, &opts, step_timeout_ms) {
                    Ok(bytes) => {
                        if let Some(exp_name) = step.obj.get("expectFile").and_then(Value::as_str) {
                            match std::fs::read_to_string(fixture_dir.join(exp_name)) {
                                Ok(expected_text) => {
                                    let actual_text = String::from_utf8_lossy(&bytes);
                                    if let Some((line_no, act, exp)) =
                                        first_line_diff(&actual_text, &expected_text)
                                    {
                                        fail(format!(
                                            "the file differs from {exp_name}: line {line_no}: \"{act}\", expected \"{exp}\""
                                        ));
                                    }
                                }
                                Err(e) => fail(format!("read {exp_name}: {e}")),
                            }
                        }
                    }
                    Err(e) => fail(format_host_err(e, step_timeout_ms)),
                }
            }
            "import" => {
                let id = step.obj.get("import").and_then(Value::as_str).unwrap_or("");
                let file_name = step.obj.get("file").and_then(Value::as_str).unwrap_or("");
                match std::fs::read(fixture_dir.join(file_name)) {
                    Ok(bytes) => match target.import_format(id, &bytes, file_name, step_timeout_ms)
                    {
                        Ok(raw) => {
                            if let Some(expected) = step.obj.get("expect") {
                                let actual: Value =
                                    serde_json::from_str(&raw).unwrap_or(Value::String(raw));
                                if let Some(diff) = first_json_mismatch(expected, &actual, "") {
                                    fail(diff);
                                }
                            }
                        }
                        Err(e) => fail(format_host_err(e, step_timeout_ms)),
                    },
                    Err(e) => fail(format!("read {file_name}: {e}")),
                }
            }
            "expectDocument" => {
                let exp_name = step
                    .obj
                    .get("expectDocument")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                match std::fs::read_to_string(fixture_dir.join(exp_name)) {
                    Ok(expected_text) => {
                        let actual_text = shared
                            .lock()
                            .unwrap()
                            .doc
                            .as_ref()
                            .map(AssDocument::serialize_ass)
                            .unwrap_or_default();
                        if let Some((line_no, act, exp)) =
                            first_line_diff(&actual_text, &expected_text)
                        {
                            fail(format!(
                                "the Document differs from {exp_name}: line {line_no}: \"{act}\", expected \"{exp}\""
                            ));
                        }
                    }
                    Err(e) => fail(format!("read {exp_name}: {e}")),
                }
            }
            _ => {}
        }
    }

    let report = HarnessReport {
        ok: failed.is_empty(),
        plugin: meta.id.to_owned(),
        name: meta.name.to_owned(),
        version: meta.version.to_owned(),
        steps: steps.len(),
        failed,
    };

    if json_mode {
        let _ = writeln!(
            out,
            "{}",
            serde_json::to_string_pretty(&report).unwrap_or_else(|_| "{}".into())
        );
    } else {
        let _ = writeln!(out, "Testing {} {} ({})", meta.name, meta.version, meta.id);
        for f in &report.failed {
            let _ = writeln!(out, "{script_name}:{}: {}: {}", f.line, f.step, f.detail);
        }
        if report.failed.is_empty() {
            let _ = writeln!(out, "All {} steps passed.", report.steps);
        } else {
            let _ = writeln!(
                out,
                "{} of {} steps failed.",
                report.failed.len(),
                report.steps
            );
        }
    }

    if report.ok { 0 } else { 1 }
}

pub fn run_plugin_tests(args: &HarnessArgs, out: &mut dyn Write) -> i32 {
    if let Some(problem) = &args.problem {
        let _ = writeln!(out, "hikarisub --test-plugin: {problem}");
        return 2;
    }
    if !args.folder.is_dir() {
        let _ = writeln!(
            out,
            "hikarisub --test-plugin: there is no plugin folder at {}",
            args.folder.display()
        );
        return 2;
    }
    let manifest_path = args.folder.join(MANIFEST_NAME);
    let manifest_raw = match std::fs::read_to_string(&manifest_path) {
        Ok(s) => s,
        Err(e) => {
            let _ = writeln!(
                out,
                "hikarisub --test-plugin: could not read {}: {e}",
                manifest_path.display()
            );
            return 2;
        }
    };
    let manifest = match parse_manifest(&manifest_raw, 1) {
        Ok(m) => m,
        Err(e) => {
            let _ = writeln!(
                out,
                "hikarisub --test-plugin: invalid manifest at {}: {}",
                e.at, e.detail
            );
            return 2;
        }
    };

    let wasm_path = match &args.wasm_override {
        Some(p) => p.clone(),
        None if !manifest.wasm.is_empty() => args.folder.join(&manifest.wasm),
        None if !manifest.main.is_empty() => args.folder.join(&manifest.main),
        None => {
            let _ = writeln!(
                out,
                "hikarisub --test-plugin: manifest has no runnable WASM entry"
            );
            return 2;
        }
    };

    let doc = if let Some(doc_path) = &args.document {
        match std::fs::read_to_string(doc_path) {
            Ok(raw) => AssDocument::parse_ass(1, &raw),
            Err(e) => {
                let _ = writeln!(
                    out,
                    "hikarisub --test-plugin: could not read document {}: {e}",
                    doc_path.display()
                );
                return 2;
            }
        }
    } else {
        AssDocument::parse_ass(
            1,
            "[Script Info]\nScriptType: v4.00+\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
        )
    };

    let data_dir = std::env::temp_dir().join(format!("hikari-test-plugin-{}", std::process::id()));
    let files = if manifest.programs.is_empty() && manifest.permissions.files.is_empty() {
        None
    } else {
        match HarnessFiles::new(&manifest, &args.folder, data_dir.clone()) {
            Ok(files) => Some(files),
            Err(e) => {
                let _ = writeln!(out, "hikarisub --test-plugin: its programs: {e}");
                return 2;
            }
        }
    };
    let shared = Arc::new(Mutex::new(HarnessState {
        doc: Some(doc),
        settings: HashMap::new(),
        answers: VecDeque::new(),
        files,
    }));
    let engine = match SharedEngine::new() {
        Ok(e) => e,
        Err(e) => {
            let _ = writeln!(out, "hikarisub --test-plugin: {e}");
            return 2;
        }
    };
    let component = match engine.compile_file(&wasm_path) {
        Ok(c) => c,
        Err(e) => {
            let _ = writeln!(out, "hikarisub --test-plugin: {e}");
            return 2;
        }
    };
    let catalog = PluginCatalog::load_for_locale(&args.folder, "en").unwrap_or_default();
    let tier = match manifest.tier {
        TrustTier::Restricted => Tier::Restricted,
        TrustTier::Unrestricted => Tier::Unrestricted,
    };
    let mut instance = match engine.instantiate(
        &component,
        DEFAULT_MEMORY_CAP_BYTES,
        catalog,
        PluginPermissions {
            background: manifest.permissions.background.is_some(),
            ..Default::default()
        },
        Box::new(HarnessCallbacks {
            state: Arc::clone(&shared),
        }),
    ) {
        Ok(i) => i,
        Err(e) => {
            let _ = writeln!(out, "hikarisub --test-plugin: {e}");
            return 2;
        }
    };
    if let Err(e) = instance.init(&manifest.id, &manifest.version, "en", tier, "{}") {
        let _ = writeln!(out, "hikarisub --test-plugin: init failed: {e}");
        return 2;
    }

    let mut target = WasmHarnessTarget { engine, instance };
    let code = run_plugin_tests_with_target(
        PluginTestMeta {
            id: &manifest.id,
            name: &manifest.name,
            version: &manifest.version,
        },
        &args.script,
        args.step_timeout_ms,
        args.json,
        Arc::clone(&shared),
        &mut target,
        out,
    );
    if let Some(files) = shared.lock().unwrap().files.as_ref() {
        files.end();
    }
    let _ = std::fs::remove_dir_all(&data_dir);
    code
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::fs;

    struct MockHarnessTarget {
        state: Arc<Mutex<HarnessState>>,
    }

    impl HarnessTarget for MockHarnessTarget {
        fn run_command(
            &mut self,
            id: &str,
            args_json: &str,
            timeout_ms: u64,
        ) -> Result<String, HostError> {
            match id {
                "greet" => {
                    let args: Value = serde_json::from_str(args_json).unwrap_or(Value::Null);
                    let who = args.get("who").and_then(Value::as_str).unwrap_or("you");
                    Ok(json!({ "hello": who }).to_string())
                }
                "ask" => {
                    let text = self
                        .state
                        .lock()
                        .unwrap()
                        .take_input_box_answer()
                        .map_err(HostError::Plugin)?;
                    Ok(json!({ "answered": text }).to_string())
                }
                "shout" => {
                    let mut guard = self.state.lock().unwrap();
                    if let Some(doc) = guard.doc.as_mut() {
                        for line in &mut doc.lines {
                            line.text = line.text.to_uppercase();
                        }
                        doc.revision += 1;
                    }
                    Ok(json!({ "ok": true }).to_string())
                }
                "spin" => {
                    thread::sleep(Duration::from_millis(timeout_ms.min(20)));
                    Err(HostError::Stopped)
                }
                other => Err(HostError::Plugin(format!("unknown command: {other}"))),
            }
        }

        fn on_event(
            &mut self,
            _name: &str,
            _payload_json: &str,
            _timeout_ms: u64,
        ) -> Result<(), HostError> {
            Ok(())
        }

        fn provide_completion(
            &mut self,
            _request_json: &str,
            _timeout_ms: u64,
        ) -> Result<Option<String>, HostError> {
            Ok(Some(json!({ "items": [{ "label": "\\fad" }] }).to_string()))
        }

        fn provide_hover(
            &mut self,
            _request_json: &str,
            _timeout_ms: u64,
        ) -> Result<Option<String>, HostError> {
            Ok(Some(json!({ "text": "Fade" }).to_string()))
        }

        fn export_format(
            &mut self,
            _id: &str,
            _snapshot_json: &str,
            _options_json: &str,
            _timeout_ms: u64,
        ) -> Result<Vec<u8>, HostError> {
            let guard = self.state.lock().unwrap();
            let mut out = String::new();
            if let Some(doc) = &guard.doc {
                for l in &doc.lines {
                    out.push_str(&format!("{}|{}|{}\n", l.start_ms, l.end_ms, l.text));
                }
            }
            Ok(out.into_bytes())
        }

        fn import_format(
            &mut self,
            _id: &str,
            _bytes: &[u8],
            _filename: &str,
            _timeout_ms: u64,
        ) -> Result<String, HostError> {
            Ok(json!({ "lines": 2 }).to_string())
        }
    }

    const EPISODE_ASS: &str = "\
[Script Info]
ScriptType: v4.00+

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,first
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,second
";

    const SHOUTED_ASS: &str = "\
[Script Info]
ScriptType: v4.00+

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,FIRST
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,SECOND
";

    fn run_mock(dir: &Path, script_name: &str, timeout_ms: u64, json_mode: bool) -> (i32, String) {
        let shared = Arc::new(Mutex::new(HarnessState {
            doc: Some(AssDocument::parse_ass(1, EPISODE_ASS)),
            settings: HashMap::new(),
            answers: VecDeque::new(),
            files: None,
        }));
        let mut target = MockHarnessTarget {
            state: Arc::clone(&shared),
        };
        let mut out = Vec::new();
        let code = run_plugin_tests_with_target(
            PluginTestMeta {
                id: "com.example.harness",
                name: "Harness",
                version: "1.0.0",
            },
            &dir.join(script_name),
            timeout_ms,
            json_mode,
            shared,
            &mut target,
            &mut out,
        );
        (code, String::from_utf8(out).unwrap())
    }

    #[test]
    fn every_step_kind_passes() {
        let dir = std::env::temp_dir().join(format!("hikari-harness-pass-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("shouted.ass"), SHOUTED_ASS).unwrap();
        fs::write(dir.join("cues.cue"), "0|1000|FIRST\n1000|2000|SECOND\n").unwrap();
        let ask_step = json!({"run": "ask", "expect": {"answered": "\"ok\""}}).to_string();
        let script = [
            json!({"run": "greet", "args": {"who": "Ana"}, "expect": {"hello": "Ana"}}).to_string(),
            json!({"answer": {"text": "ok"}}).to_string(),
            ask_step,
            json!({"call": "lines.list", "expect": {"total": 2}}).to_string(),
            json!({"complete": {"text": "\\fa"}, "expect": {"items": [{"label": "\\fad"}]}})
                .to_string(),
            json!({"hover": {"text": "\\fad"}, "expect": {"text": "Fade"}}).to_string(),
            json!({"event": "document.changed"}).to_string(),
            json!({"setting": "mode", "value": "strict"}).to_string(),
            json!({"select": [1]}).to_string(),
            json!({"run": "shout", "expect": {"ok": true}}).to_string(),
            json!({"expectDocument": "shouted.ass"}).to_string(),
            json!({"export": "cues", "expectFile": "cues.cue"}).to_string(),
            json!({"import": "cues", "file": "cues.cue", "expect": {"lines": 2}}).to_string(),
        ]
        .join("\n")
            + "\n";
        fs::write(dir.join("pass.jsonl"), script).unwrap();

        let (code, output) = run_mock(&dir, "pass.jsonl", 10_000, false);
        assert_eq!(code, 0, "{output}");
        assert!(output.starts_with("Testing Harness 1.0.0 (com.example.harness)\n"));
        assert!(output.ends_with("All 13 steps passed.\n"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn each_failed_step_says_where_and_why() {
        let dir = std::env::temp_dir().join(format!("hikari-harness-fail-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("shouted.ass"), SHOUTED_ASS).unwrap();
        fs::write(
            dir.join("fail.jsonl"),
            concat!(
                r#"{"run": "greet", "args": {"who": "Ana"}, "expect": {"hello": "Bo"}}"#,
                "\n",
                r#"{"call": "lines.list", "expect": {"total": 3}}"#,
                "\n",
                r#"{"run": "ask"}"#,
                "\n",
                r#"{"expectDocument": "shouted.ass"}"#,
                "\n",
            ),
        )
        .unwrap();

        let (code, output) = run_mock(&dir, "fail.jsonl", 10_000, false);
        assert_eq!(code, 1, "{output}");
        assert!(output.contains("fail.jsonl:1: run: /hello: \"Ana\", expected \"Bo\"\n"));
        assert!(output.contains("fail.jsonl:2: call: /total: 2, expected 3\n"));
        assert!(
            output
                .contains("fail.jsonl:3: run: an input box opened with no answer step before it\n")
        );
        assert!(output.contains(
            "fail.jsonl:4: expectDocument: the Document differs from shouted.ass: line 6: \"Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,first\", expected \"Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,,FIRST\"\n"
        ));
        assert!(output.ends_with("4 of 4 steps failed.\n"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn json_gives_a_report_for_machines() {
        let dir = std::env::temp_dir().join(format!("hikari-harness-json-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("shouted.ass"), SHOUTED_ASS).unwrap();
        fs::write(
            dir.join("fail.jsonl"),
            concat!(
                r#"{"run": "greet", "args": {"who": "Ana"}, "expect": {"hello": "Bo"}}"#,
                "\n",
                r#"{"call": "lines.list", "expect": {"total": 3}}"#,
                "\n",
                r#"{"run": "ask"}"#,
                "\n",
                r#"{"expectDocument": "shouted.ass"}"#,
                "\n",
            ),
        )
        .unwrap();

        let (code, output) = run_mock(&dir, "fail.jsonl", 10_000, true);
        assert_eq!(code, 1);
        let report: Value = serde_json::from_str(&output).unwrap();
        assert_eq!(report["ok"], false);
        assert_eq!(report["plugin"], "com.example.harness");
        assert_eq!(report["steps"], 4);
        assert_eq!(report["failed"][0]["line"], 1);
        assert_eq!(report["failed"][0]["step"], "run");
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn an_expected_file_matches_whatever_its_line_endings() {
        let dir = std::env::temp_dir().join(format!("hikari-harness-crlf-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(dir.join("crlf.cue"), "0|1000|first\r\n1000|2000|second\r\n").unwrap();
        fs::write(dir.join("other.cue"), "0|1000|first\r\n1000|2000|third\r\n").unwrap();
        fs::write(
            dir.join("cues.jsonl"),
            concat!(
                r#"{"export": "cues", "expectFile": "crlf.cue"}"#,
                "\n",
                r#"{"export": "cues", "expectFile": "other.cue"}"#,
                "\n",
            ),
        )
        .unwrap();

        let (code, output) = run_mock(&dir, "cues.jsonl", 10_000, false);
        assert_eq!(code, 1, "{output}");
        assert!(!output.contains("cues.jsonl:1:"));
        assert!(output.contains(
            "cues.jsonl:2: export: the file differs from other.cue: line 2: \"1000|2000|second\", expected \"1000|2000|third\"\n"
        ));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn a_stuck_step_times_out() {
        let dir =
            std::env::temp_dir().join(format!("hikari-harness-timeout-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("stuck.jsonl"),
            concat!(
                r#"{"run": "spin"}"#,
                "\n",
                r#"{"run": "greet", "expect": {"hello": "you"}}"#,
                "\n",
            ),
        )
        .unwrap();

        let (code, output) = run_mock(&dir, "stuck.jsonl", 1500, false);
        assert_eq!(code, 1, "{output}");
        assert!(output.contains("stuck.jsonl:1: run: timed out after 1500 ms\n"));
        assert!(output.ends_with("1 of 2 steps failed.\n"));
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn what_stops_the_tests_from_running_exits_with_two() {
        let mut out = Vec::new();
        let missing = HarnessArgs {
            folder: PathBuf::from("/nonexistent-hikari-plugin-dir-12345"),
            script: PathBuf::from("pass.jsonl"),
            ..Default::default()
        };
        assert_eq!(run_plugin_tests(&missing, &mut out), 2);
        let text = String::from_utf8(out).unwrap();
        assert!(text.starts_with("hikarisub --test-plugin: there is no plugin folder at "));

        let dir = std::env::temp_dir().join(format!("hikari-harness-bad-{}", std::process::id()));
        let _ = fs::remove_dir_all(&dir);
        fs::create_dir_all(&dir).unwrap();
        fs::write(
            dir.join("bad.jsonl"),
            concat!(r#"{"run": "greet"}"#, "\n", r#"{"wait": 5}"#, "\n"),
        )
        .unwrap();
        let (code, output) = run_mock(&dir, "bad.jsonl", 10_000, false);
        assert_eq!(code, 2, "{output}");
        assert!(output.contains("bad.jsonl:2: a step needs one of run, event, call"));
        let _ = fs::remove_dir_all(&dir);

        let mut out = Vec::new();
        let usage = HarnessArgs {
            problem: Some("--test-plugin needs a plugin folder and a tests.jsonl file".into()),
            ..Default::default()
        };
        assert_eq!(run_plugin_tests(&usage, &mut out), 2);
    }
}
