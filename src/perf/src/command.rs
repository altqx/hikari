use std::fs::{self, File};
use std::io::{self, Write};
use std::path::Path;

use serde::{Deserialize, Serialize};
use serde_json::Value;

pub const PERF_COMMANDS_ENV: &str = "HIKARISUB_PERF_COMMANDS";
pub const PERF_COMMAND_OUT_ENV: &str = "HIKARISUB_PERF_COMMAND_OUT";

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CommandRequest {
    pub id: String,
    #[serde(default)]
    pub args: Value,
    #[serde(default)]
    pub settle_frames: u32,
}

impl CommandRequest {
    pub fn new(id: impl Into<String>) -> Self {
        Self {
            id: id.into(),
            args: Value::Null,
            settle_frames: 0,
        }
    }

    pub fn with_args(mut self, args: Value) -> Self {
        self.args = args;
        self
    }

    pub fn with_settle_frames(mut self, frames: u32) -> Self {
        self.settle_frames = frames;
        self
    }
}

#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
pub struct CommandResponse {
    pub id: String,
    pub ok: bool,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub error: Option<String>,
    #[serde(default, skip_serializing_if = "Value::is_null")]
    pub result: Value,
    pub elapsed_ns: u64,
}

impl CommandResponse {
    pub fn ok(id: impl Into<String>, result: Value, elapsed_ns: u64) -> Self {
        Self {
            id: id.into(),
            ok: true,
            error: None,
            result,
            elapsed_ns,
        }
    }

    pub fn err(id: impl Into<String>, error: impl Into<String>, elapsed_ns: u64) -> Self {
        Self {
            id: id.into(),
            ok: false,
            error: Some(error.into()),
            result: Value::Null,
            elapsed_ns,
        }
    }
}

pub fn parse_requests(jsonl: &str) -> Result<Vec<CommandRequest>, serde_json::Error> {
    let mut requests = Vec::new();
    for line in jsonl.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() || trimmed.starts_with('#') {
            continue;
        }
        requests.push(serde_json::from_str(trimmed)?);
    }
    Ok(requests)
}

pub fn read_requests(path: &Path) -> io::Result<Vec<CommandRequest>> {
    let text = fs::read_to_string(path)?;
    parse_requests(&text).map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))
}

pub fn write_responses(path: &Path, responses: &[CommandResponse]) -> io::Result<()> {
    if let Some(parent) = path.parent()
        && !parent.as_os_str().is_empty()
    {
        fs::create_dir_all(parent)?;
    }
    let mut file = File::create(path)?;
    for response in responses {
        let line = serde_json::to_string(response)
            .map_err(|err| io::Error::new(io::ErrorKind::InvalidData, err))?;
        writeln!(file, "{line}")?;
    }
    Ok(())
}

pub fn format_trace_event(id: &str, phase: &str, ns: i64, ok: Option<bool>) -> String {
    match ok {
        Some(flag) => format!("command.{id}.{phase} {ns} ok={}", i32::from(flag)),
        None => format!("command.{id}.{phase} {ns}"),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use serde_json::json;

    #[test]
    fn parses_jsonl_requests_with_defaults() {
        let script = r#"
# open and save
{"id": "GLOBAL_OPEN_SUBS", "args": {"path": "sample.ass"}, "settle_frames": 2}
{"id": "GLOBAL_SAVE_SUBS"}
"#;
        let parsed = parse_requests(script).expect("valid jsonl");
        assert_eq!(parsed.len(), 2);
        assert_eq!(parsed[0].id, "GLOBAL_OPEN_SUBS");
        assert_eq!(parsed[0].args, json!({"path": "sample.ass"}));
        assert_eq!(parsed[0].settle_frames, 2);
        assert_eq!(parsed[1].id, "GLOBAL_SAVE_SUBS");
        assert_eq!(parsed[1].args, Value::Null);
        assert_eq!(parsed[1].settle_frames, 0);
    }

    #[test]
    fn round_trips_responses_as_jsonl() {
        let dir = std::env::temp_dir().join(format!("hikari-cmd-test-{}", std::process::id()));
        let path = dir.join("responses.jsonl");
        let responses = vec![
            CommandResponse::ok("GLOBAL_SAVE_SUBS", json!({"bytes": 42}), 1_250_000),
            CommandResponse::err("GRID_DUPLICATE", "window required", 500),
        ];
        write_responses(&path, &responses).expect("write responses");
        let text = fs::read_to_string(&path).expect("read responses");
        let parsed: Vec<CommandResponse> = text
            .lines()
            .map(|l| serde_json::from_str(l).expect("valid response line"))
            .collect();
        assert_eq!(parsed, responses);
        let _ = fs::remove_dir_all(&dir);
    }

    #[test]
    fn formats_command_trace_lines() {
        assert_eq!(
            format_trace_event("GLOBAL_SAVE_SUBS", "start", 1000, None),
            "command.GLOBAL_SAVE_SUBS.start 1000"
        );
        assert_eq!(
            format_trace_event("GLOBAL_SAVE_SUBS", "end", 2500, Some(true)),
            "command.GLOBAL_SAVE_SUBS.end 2500 ok=1"
        );
    }
}
