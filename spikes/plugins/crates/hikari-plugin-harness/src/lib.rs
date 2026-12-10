#![forbid(unsafe_code)]

use hikari_plugin_host::i18n::Catalog;
use hikari_plugin_host::wit::hikari::plugin::types::{ApiError, Tier};
use hikari_plugin_host::{DEFAULT_MEMORY_CAP_BYTES, HostCallbacks, SharedEngine};
use serde_json::{Value, json};
use std::collections::{HashMap, VecDeque};
use std::path::Path;
use std::sync::{Arc, Mutex};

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
    pub problems: Vec<Value>,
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
            if in_events
                && (line.starts_with("Dialogue:") || line.starts_with("Comment:"))
            {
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
            problems: Vec::new(),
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
struct SharedState {
    doc: Option<AssDocument>,
    settings: HashMap<String, String>,
    answers: VecDeque<Value>,
}

struct HarnessCallbacks {
    state: Arc<Mutex<SharedState>>,
}

impl HarnessCallbacks {
    fn handle_api(&self, operation: &str, params_json: &str) -> Result<String, ApiError> {
        let params: Value = serde_json::from_str(params_json).unwrap_or(Value::Null);
        let mut guard = self.state.lock().unwrap();
        let doc = guard.doc.as_mut().ok_or_else(|| ApiError {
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
                let limit = params
                    .get("limit")
                    .and_then(Value::as_u64)
                    .unwrap_or(5_000) as usize;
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
                        if let Some(c) = fields.get("comment").and_then(Value::as_bool) {
                            line.comment = c;
                            changed = true;
                        }
                    }
                }
                if changed {
                    doc.revision += 1;
                }
                Ok(json!({
                    "revision": doc.revision,
                    "inserted": [],
                    "changed": changed,
                })
                .to_string())
            }
            "problems.set" => {
                let items = params
                    .get("problems")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                doc.problems = items;
                Ok(json!({ "count": doc.problems.len() }).to_string())
            }
            "problems.clear" => {
                doc.problems.clear();
                Ok(json!({ "count": 0 }).to_string())
            }
            "problems.list" => Ok(json!({
                "document": doc.id,
                "count": doc.problems.len(),
                "problems": doc.problems,
            })
            .to_string()),
            other => Err(ApiError {
                code: "not_found".into(),
                message: format!("unknown operation: {other}"),
                data_json: None,
            }),
        }
    }
}

impl HostCallbacks for HarnessCallbacks {
    fn api_call(&mut self, operation: &str, params_json: &str) -> Result<String, ApiError> {
        self.handle_api(operation, params_json)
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
        let mut guard = self.state.lock().unwrap();
        let ans = guard
            .answers
            .pop_front()
            .ok_or_else(|| "no scripted answer for input_box".to_owned())?;
        let text = ans
            .get("text")
            .ok_or_else(|| "scripted answer missing 'text'".to_owned())?;
        Ok(text.to_string())
    }

    fn quick_pick(&mut self, _spec_json: &str) -> Result<String, String> {
        let mut guard = self.state.lock().unwrap();
        let ans = guard
            .answers
            .pop_front()
            .ok_or_else(|| "no scripted answer for quick_pick".to_owned())?;
        let pick = ans
            .get("pick")
            .ok_or_else(|| "scripted answer missing 'pick'".to_owned())?;
        Ok(pick.to_string())
    }
}

pub fn json_matches(expected: &Value, actual: &Value) -> bool {
    match (expected, actual) {
        (Value::Object(exp_map), Value::Object(act_map)) => exp_map.iter().all(|(k, v)| {
            act_map
                .get(k)
                .is_some_and(|act_v| json_matches(v, act_v))
        }),
        (Value::Array(exp_arr), Value::Array(act_arr)) => {
            exp_arr.len() == act_arr.len()
                && exp_arr
                    .iter()
                    .zip(act_arr.iter())
                    .all(|(e, a)| json_matches(e, a))
        }
        _ => expected == actual,
    }
}

#[derive(Debug)]
pub struct ScriptReport {
    pub total_steps: usize,
    pub failures: Vec<String>,
}

pub fn run_jsonl_script(
    plugin_dir: &Path,
    wasm_path: &Path,
    document_path: Option<&Path>,
    script_path: &Path,
    initial_settings: HashMap<String, String>,
) -> Result<ScriptReport, String> {
    let manifest_raw = std::fs::read_to_string(plugin_dir.join("hikari-plugin.json"))
        .map_err(|e| format!("read manifest: {e}"))?;
    let manifest: Value =
        serde_json::from_str(&manifest_raw).map_err(|e| format!("parse manifest: {e}"))?;
    let plugin_id = manifest
        .get("id")
        .and_then(Value::as_str)
        .unwrap_or("plugin")
        .to_owned();
    let version = manifest
        .get("version")
        .and_then(Value::as_str)
        .unwrap_or("0.1.0")
        .to_owned();

    let doc = if let Some(path) = document_path {
        let raw = std::fs::read_to_string(path).map_err(|e| format!("read document: {e}"))?;
        AssDocument::parse_ass(1, &raw)
    } else {
        AssDocument::parse_ass(
            1,
            "[Script Info]\nScriptType: v4.00+\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
        )
    };

    let shared = Arc::new(Mutex::new(SharedState {
        doc: Some(doc),
        settings: initial_settings,
        answers: VecDeque::new(),
    }));
    let direct = HarnessCallbacks {
        state: Arc::clone(&shared),
    };

    let engine = SharedEngine::new().map_err(|e| e.to_string())?;
    let component = engine.compile_file(wasm_path).map_err(|e| e.to_string())?;
    let catalog = Catalog::load_plugin_locale(plugin_dir, "en");
    let mut instance = engine
        .instantiate(
            &component,
            DEFAULT_MEMORY_CAP_BYTES,
            catalog,
            Box::new(HarnessCallbacks {
                state: Arc::clone(&shared),
            }),
        )
        .map_err(|e| e.to_string())?;
    instance
        .init(&plugin_id, &version, "en", Tier::Restricted, "{}")
        .map_err(|e| format!("plugin init failed: {e}"))?;

    let script_raw =
        std::fs::read_to_string(script_path).map_err(|e| format!("read script: {e}"))?;
    let fixture_dir = script_path.parent().unwrap_or_else(|| Path::new("."));

    let mut total_steps = 0usize;
    let mut failures = Vec::new();

    for (line_idx, raw) in script_raw.lines().enumerate() {
        let trimmed = raw.trim();
        if trimmed.is_empty() {
            continue;
        }
        total_steps += 1;
        let line_no = line_idx + 1;
        let step: Value = match serde_json::from_str(trimmed) {
            Ok(v) => v,
            Err(e) => {
                failures.push(format!("line {line_no}: invalid json: {e}"));
                continue;
            }
        };

        if let Some(ans) = step.get("answer") {
            shared.lock().unwrap().answers.push_back(ans.clone());
            continue;
        }

        if let Some(cmd) = step.get("run").and_then(Value::as_str) {
            let args_json = step
                .get("args")
                .map(Value::to_string)
                .unwrap_or_else(|| "{}".into());
            match instance.run_command(cmd, &args_json, "{}") {
                Ok(out) => {
                    if let Some(expected) = step.get("expect") {
                        let actual: Value =
                            serde_json::from_str(&out).unwrap_or(Value::String(out));
                        if !json_matches(expected, &actual) {
                            failures.push(format!(
                                "line {line_no}: run '{cmd}' expected {expected}, got {actual}"
                            ));
                        }
                    }
                }
                Err(e) => failures.push(format!("line {line_no}: run '{cmd}' failed: {e}")),
            }
            continue;
        }

        if let Some(event) = step.get("event").and_then(Value::as_str) {
            let data_json = step
                .get("data")
                .map(Value::to_string)
                .unwrap_or_else(|| "{}".into());
            if let Err(e) = instance.on_event(event, &data_json) {
                failures.push(format!("line {line_no}: event '{event}' failed: {e}"));
            }
            continue;
        }

        if let Some(op) = step.get("call").and_then(Value::as_str) {
            let params_json = step
                .get("params")
                .map(Value::to_string)
                .unwrap_or_else(|| "{}".into());
            match direct.handle_api(op, &params_json) {
                Ok(out) => {
                    if let Some(expected) = step.get("expect") {
                        let actual: Value =
                            serde_json::from_str(&out).unwrap_or(Value::String(out));
                        if !json_matches(expected, &actual) {
                            failures.push(format!(
                                "line {line_no}: call '{op}' expected {expected}, got {actual}"
                            ));
                        }
                    }
                }
                Err(e) => failures.push(format!(
                    "line {line_no}: call '{op}' failed: {}: {}",
                    e.code, e.message
                )),
            }
            continue;
        }

        if let Some(req) = step.get("complete") {
            match instance.provide_completion(&req.to_string()) {
                Ok(opt) => {
                    let actual = match opt {
                        Some(s) => serde_json::from_str(&s).unwrap_or(Value::String(s)),
                        None => Value::Null,
                    };
                    if let Some(expected) = step.get("expect")
                        && !json_matches(expected, &actual)
                    {
                        failures.push(format!(
                            "line {line_no}: complete expected {expected}, got {actual}"
                        ));
                    }
                }
                Err(e) => failures.push(format!("line {line_no}: complete failed: {e}")),
            }
            continue;
        }

        if let Some(req) = step.get("hover") {
            match instance.provide_hover(&req.to_string()) {
                Ok(opt) => {
                    let actual = match opt {
                        Some(s) => serde_json::from_str(&s).unwrap_or(Value::String(s)),
                        None => Value::Null,
                    };
                    if let Some(expected) = step.get("expect")
                        && !json_matches(expected, &actual)
                    {
                        failures.push(format!(
                            "line {line_no}: hover expected {expected}, got {actual}"
                        ));
                    }
                }
                Err(e) => failures.push(format!("line {line_no}: hover failed: {e}")),
            }
            continue;
        }

        if let Some(format_id) = step.get("export").and_then(Value::as_str) {
            let snapshot = shared
                .lock()
                .unwrap()
                .doc
                .as_ref()
                .map(AssDocument::snapshot_json)
                .unwrap_or(Value::Null);
            let opts = step
                .get("options")
                .map(Value::to_string)
                .unwrap_or_else(|| "{}".into());
            match instance.export_format(format_id, &snapshot.to_string(), &opts) {
                Ok(bytes) => {
                    if let Some(expect_file) = step.get("expectFile").and_then(Value::as_str) {
                        let expected = std::fs::read(fixture_dir.join(expect_file))
                            .map_err(|e| format!("line {line_no}: read {expect_file}: {e}"))?;
                        if normalize_crlf(&bytes) != normalize_crlf(&expected) {
                            failures.push(format!(
                                "line {line_no}: export '{format_id}' differed from {expect_file}"
                            ));
                        }
                    }
                }
                Err(e) => failures.push(format!("line {line_no}: export '{format_id}' failed: {e}")),
            }
            continue;
        }

        if let Some(expect_doc) = step.get("expectDocument").and_then(Value::as_str) {
            let expected = std::fs::read_to_string(fixture_dir.join(expect_doc))
                .map_err(|e| format!("line {line_no}: read {expect_doc}: {e}"))?;
            let actual = shared
                .lock()
                .unwrap()
                .doc
                .as_ref()
                .map(AssDocument::serialize_ass)
                .unwrap_or_default();
            if normalize_crlf(actual.as_bytes()) != normalize_crlf(expected.as_bytes()) {
                failures.push(format!(
                    "line {line_no}: document did not match {expect_doc}"
                ));
            }
            continue;
        }

        failures.push(format!("line {line_no}: unrecognized harness step"));
    }

    Ok(ScriptReport {
        total_steps,
        failures,
    })
}

fn normalize_crlf(bytes: &[u8]) -> Vec<u8> {
    bytes.iter().copied().filter(|&b| b != b'\r').collect()
}
