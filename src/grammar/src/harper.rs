use crate::projection::utf16_to_byte;
use crate::text::plain_message;
use serde_json::{Map, Value, json};
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Arc, Mutex};
use std::thread::{self, JoinHandle};

const MAX_LSP_CONTENT_LENGTH: usize = 16 * 1024 * 1024;
const MAX_LSP_HEADER_LINE: usize = 8 * 1024;
const MAX_LSP_HEADER_COUNT: usize = 64;

/// One grammar diagnostic reported by `harper-ls`, with UTF-16 offsets `[start, end)` in checked text.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct GrammarFinding {
    pub start: usize,
    pub end: usize,
    pub rule: String,
    pub message: String,
    pub suggestions: Vec<String>,
    pub word: bool,
}

/// Callback invoked when a check ticket finishes with its findings.
pub type CheckedHandler = Arc<dyn Fn(u64, Vec<GrammarFinding>) + Send + Sync>;
/// Callback invoked if `harper-ls` fails to start or exits unexpectedly.
pub type FailedHandler = Arc<dyn Fn(String) + Send + Sync>;

type CheckedEvent = (u64, Vec<GrammarFinding>, Option<CheckedHandler>);
type FailedEvent = (String, Option<FailedHandler>);

struct PendingCheck {
    text: String,
    uri: String,
    opened: bool,
    findings: Vec<GrammarFinding>,
    actions_pending: usize,
}

struct ProcessHandle {
    generation: u64,
    child: Child,
    stdin: ChildStdin,
    reader: Option<JoinHandle<()>>,
}

struct ClientState {
    program: PathBuf,
    working_dir: PathBuf,
    settings: Map<String, Value>,
    process: Option<ProcessHandle>,
    ready: bool,
    starts: usize,
    generation: u64,
    next_id: i64,
    next_ticket: u64,
    checks: BTreeMap<u64, PendingCheck>,
    requests: BTreeMap<i64, (u64, Option<usize>)>,
    on_checked: Option<CheckedHandler>,
    on_failed: Option<FailedHandler>,
}

fn utf16_len(text: &str) -> usize {
    text.chars().map(char::len_utf16).sum()
}

fn offset_of(text: &str, pos: &Value) -> usize {
    let mut line = pos.get("line").and_then(Value::as_i64).unwrap_or(0).max(0) as usize;
    let character = pos
        .get("character")
        .and_then(Value::as_i64)
        .unwrap_or(0)
        .max(0) as usize;
    let total = utf16_len(text);
    let mut u16_at = 0usize;
    let mut byte_at = 0usize;
    while line > 0 && byte_at < text.len() {
        if let Some(rel) = text[byte_at..].find('\n') {
            u16_at += utf16_len(&text[byte_at..byte_at + rel + 1]);
            byte_at += rel + 1;
            line -= 1;
        } else {
            return total;
        }
    }
    total.min(u16_at + character)
}

fn position_of(text: &str, utf16_offset: usize) -> Value {
    let byte_offset = utf16_to_byte(text, utf16_offset).unwrap_or(text.len());
    let prefix = &text[..byte_offset];
    let line = prefix.bytes().filter(|&b| b == b'\n').count();
    let line_start = prefix.rfind('\n').map_or(0, |idx| idx + 1);
    let character = utf16_len(&prefix[line_start..]);
    json!({ "line": line, "character": character })
}

fn range_of(text: &str, range: &Value) -> (usize, usize) {
    let start = range.get("start").map_or(0, |v| offset_of(text, v));
    let end = range.get("end").map_or(0, |v| offset_of(text, v));
    (start, end)
}

fn send_raw(stdin: &mut ChildStdin, mut message: Map<String, Value>) -> bool {
    message.insert("jsonrpc".to_owned(), Value::String("2.0".to_owned()));
    let Ok(body) = serde_json::to_vec(&Value::Object(message)) else {
        return false;
    };
    let header = format!("Content-Length: {}\r\n\r\n", body.len());
    stdin.write_all(header.as_bytes()).is_ok()
        && stdin.write_all(&body).is_ok()
        && stdin.flush().is_ok()
}

impl ClientState {
    fn send(&mut self, message: Map<String, Value>) {
        if let Some(proc) = self.process.as_mut() {
            let _ = send_raw(&mut proc.stdin, message);
        }
    }

    fn request(&mut self, method: &str, params: Value, ticket: u64, finding: Option<usize>) {
        let id = self.next_id;
        self.next_id += 1;
        self.requests.insert(id, (ticket, finding));
        let mut obj = Map::new();
        obj.insert("id".to_owned(), json!(id));
        obj.insert("method".to_owned(), json!(method));
        obj.insert("params".to_owned(), params);
        self.send(obj);
    }

    fn notify(&mut self, method: &str, params: Value) {
        let mut obj = Map::new();
        obj.insert("method".to_owned(), json!(method));
        obj.insert("params".to_owned(), params);
        self.send(obj);
    }

    fn open_pending(&mut self) {
        if !self.ready {
            return;
        }
        let to_open: Vec<(String, String)> = self
            .checks
            .values_mut()
            .filter_map(|check| {
                if check.opened {
                    None
                } else {
                    check.opened = true;
                    Some((check.uri.clone(), check.text.clone()))
                }
            })
            .collect();
        for (uri, text) in to_open {
            self.notify(
                "textDocument/didOpen",
                json!({
                    "textDocument": {
                        "uri": uri,
                        "languageId": "plaintext",
                        "version": 1,
                        "text": text,
                    }
                }),
            );
        }
    }

    fn take_finished(&mut self, ticket: u64) -> Option<CheckedEvent> {
        let check = self.checks.remove(&ticket)?;
        self.notify(
            "textDocument/didClose",
            json!({ "textDocument": { "uri": check.uri } }),
        );
        Some((ticket, check.findings, self.on_checked.clone()))
    }

    fn handle_diagnostics(&mut self, params: &Value) -> Option<CheckedEvent> {
        let uri = params.get("uri").and_then(Value::as_str)?;
        let ticket = self
            .checks
            .iter()
            .find(|(_, c)| c.uri == uri)
            .map(|(&t, _)| t)?;
        {
            let check = self.checks.get(&ticket)?;
            if !check.opened || check.actions_pending > 0 || !check.findings.is_empty() {
                return None;
            }
        }
        let raw_diags = params
            .get("diagnostics")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();

        let mut action_requests = Vec::new();
        {
            let check = self.checks.get_mut(&ticket)?;
            for diag in &raw_diags {
                let (start, end) = diag
                    .get("range")
                    .map_or((0, 0), |r| range_of(&check.text, r));
                if start >= end {
                    continue;
                }
                let rule = match diag.get("code") {
                    Some(Value::String(s)) => s.clone(),
                    Some(Value::Number(n)) => n.to_string(),
                    _ => String::new(),
                };
                let message = plain_message(
                    diag.get("message")
                        .and_then(Value::as_str)
                        .unwrap_or_default(),
                );
                let idx = check.findings.len();
                check.findings.push(GrammarFinding {
                    start,
                    end,
                    rule,
                    message,
                    suggestions: Vec::new(),
                    word: false,
                });
                let at = position_of(&check.text, start);
                action_requests.push((idx, at, diag.clone(), check.uri.clone()));
            }
            if check.findings.is_empty() {
                return self.take_finished(ticket);
            }
            check.actions_pending = check.findings.len();
        }

        // harper-ls answers a code action with the lints at one position: ask at each start.
        for (idx, at, diag, uri) in action_requests {
            self.request(
                "textDocument/codeAction",
                json!({
                    "textDocument": { "uri": uri },
                    "range": { "start": at, "end": at },
                    "context": { "diagnostics": [diag] }
                }),
                ticket,
                Some(idx),
            );
        }
        None
    }

    fn handle_actions(
        &mut self,
        ticket: u64,
        index: usize,
        result: &Value,
    ) -> Option<CheckedEvent> {
        let finished = {
            let check = self.checks.get_mut(&ticket)?;
            if index >= check.findings.len() {
                return None;
            }
            let start_b = utf16_to_byte(&check.text, check.findings[index].start);
            let end_b = utf16_to_byte(&check.text, check.findings[index].end);
            let covered = match (start_b, end_b) {
                (Some(s), Some(e)) if s <= e => &check.text[s..e],
                _ => "",
            };
            let uri = check.uri.clone();
            let finding = &mut check.findings[index];
            if let Some(items) = result.as_array() {
                for action in items {
                    if let Some(command) = action.get("command").and_then(Value::as_str) {
                        if command == "HarperAddToUserDict"
                            && action
                                .get("arguments")
                                .and_then(Value::as_array)
                                .and_then(|a| a.first())
                                .and_then(Value::as_str)
                                == Some(covered)
                        {
                            finding.word = true;
                        }
                        continue;
                    }
                    let edits = action
                        .get("edit")
                        .and_then(|e| e.get("changes"))
                        .and_then(|c| c.get(&uri))
                        .and_then(Value::as_array);
                    if let Some(edits) = edits {
                        for edit in edits {
                            let with = edit
                                .get("newText")
                                .and_then(Value::as_str)
                                .unwrap_or_default();
                            let edit_range = edit
                                .get("range")
                                .map_or((0, 0), |r| range_of(&check.text, r));
                            // harper-ls 3.0.0 offers some fixes twice, once with a trailing space: keep the first.
                            if edit_range == (finding.start, finding.end)
                                && !finding.suggestions.iter().any(|s| s.trim() == with.trim())
                            {
                                finding.suggestions.push(with.to_owned());
                            }
                        }
                    }
                }
            }
            check.actions_pending = check.actions_pending.saturating_sub(1);
            check.actions_pending == 0
        };
        if finished {
            self.take_finished(ticket)
        } else {
            None
        }
    }

    fn handle_message(&mut self, message: Value) -> (Option<CheckedEvent>, Option<FailedEvent>) {
        if let Some(method) = message.get("method").and_then(Value::as_str) {
            if let Some(id) = message.get("id") {
                let result = if method == "workspace/configuration" {
                    let count = message
                        .get("params")
                        .and_then(|p| p.get("items"))
                        .and_then(Value::as_array)
                        .map_or(1, |items| items.len().max(1));
                    let entry = json!({ "harper-ls": Value::Object(self.settings.clone()) });
                    Value::Array(vec![entry; count])
                } else {
                    Value::Null
                };
                let mut reply = Map::new();
                reply.insert("id".to_owned(), id.clone());
                reply.insert("result".to_owned(), result);
                self.send(reply);
            } else if method == "textDocument/publishDiagnostics"
                && let Some(params) = message.get("params")
            {
                return (self.handle_diagnostics(params), None);
            }
            return (None, None);
        }

        let Some(id) = message.get("id").and_then(Value::as_i64) else {
            return (None, None);
        };
        let Some((ticket, finding)) = self.requests.remove(&id) else {
            return (None, None);
        };
        if let Some(index) = finding {
            let result = message.get("result").cloned().unwrap_or(Value::Null);
            return (self.handle_actions(ticket, index, &result), None);
        }
        if let Some(err) = message.get("error") {
            let detail = err
                .get("message")
                .and_then(Value::as_str)
                .unwrap_or("unknown error");
            let msg = format!("harper-ls refused to start: {detail}");
            let cb = self.fail_internal();
            return (None, Some((msg, cb)));
        }
        self.notify("initialized", json!({}));
        self.ready = true;
        self.open_pending();
        (None, None)
    }

    fn fail_internal(&mut self) -> Option<FailedHandler> {
        self.ready = false;
        self.requests.clear();
        self.checks.clear();
        if let Some(mut proc) = self.process.take() {
            let _ = proc.child.kill();
            let _ = proc.child.wait();
        }
        self.on_failed.clone()
    }
}

fn read_bounded_header_line<R: BufRead>(
    reader: &mut R,
    buf: &mut Vec<u8>,
) -> Result<usize, String> {
    buf.clear();
    let limit = (MAX_LSP_HEADER_LINE + 1) as u64;
    let n = reader
        .by_ref()
        .take(limit)
        .read_until(b'\n', buf)
        .map_err(|e| e.to_string())?;
    if n > MAX_LSP_HEADER_LINE {
        return Err("harper-ls sent an oversized LSP header line".to_owned());
    }
    Ok(n)
}

fn read_lsp_frame<R: BufRead>(reader: &mut R) -> Result<Option<Value>, String> {
    let mut content_length: Option<usize> = None;
    let mut raw_line = Vec::new();
    let mut saw_any = false;
    let mut header_count = 0usize;
    loop {
        let n = read_bounded_header_line(reader, &mut raw_line)?;
        if n == 0 {
            return if saw_any {
                Err("harper-ls closed stdout mid-header".to_owned())
            } else {
                Ok(None)
            };
        }
        saw_any = true;
        let line = std::str::from_utf8(&raw_line)
            .map_err(|_| "harper-ls sent non-UTF-8 LSP header".to_owned())?;
        let trimmed = line.trim();
        if trimmed.is_empty() {
            break;
        }
        header_count += 1;
        if header_count > MAX_LSP_HEADER_COUNT {
            return Err("harper-ls sent too many LSP headers".to_owned());
        }
        if let Some((key, val)) = trimmed.split_once(':')
            && key.trim().eq_ignore_ascii_case("content-length")
        {
            let parsed = val
                .trim()
                .parse::<usize>()
                .map_err(|_| "harper-ls sent an invalid Content-Length".to_owned())?;
            if parsed > MAX_LSP_CONTENT_LENGTH {
                return Err(format!(
                    "harper-ls Content-Length {parsed} exceeds limit {MAX_LSP_CONTENT_LENGTH}"
                ));
            }
            content_length = Some(parsed);
        }
    }
    let Some(length) = content_length else {
        return Err("harper-ls sent a frame without a length".to_owned());
    };
    let mut body = vec![0u8; length];
    reader.read_exact(&mut body).map_err(|e| e.to_string())?;
    match serde_json::from_slice::<Value>(&body) {
        Ok(val) => Ok(Some(val)),
        Err(_) => Ok(Some(Value::Null)),
    }
}

struct HarperClientInner {
    state: Mutex<ClientState>,
}

impl HarperClientInner {
    fn stop(&self) {
        let proc = {
            let mut st = self.state.lock().unwrap_or_else(|e| e.into_inner());
            st.generation += 1;
            st.ready = false;
            st.checks.clear();
            st.requests.clear();
            st.process.take()
        };
        if let Some(mut proc) = proc {
            drop(proc.stdin);
            let _ = proc.child.kill();
            let _ = proc.child.wait();
            if let Some(handle) = proc.reader.take()
                && handle.thread().id() != thread::current().id()
            {
                let _ = handle.join();
            }
        }
    }
}

struct HarperClientHandle {
    inner: Arc<HarperClientInner>,
}

impl Drop for HarperClientHandle {
    fn drop(&mut self) {
        self.inner.stop();
    }
}

/// Async LSP client driving `harper-ls --stdio` over stdin/stdout Content-Length framing.
#[derive(Clone)]
pub struct HarperClient {
    handle: Arc<HarperClientHandle>,
}

impl HarperClient {
    pub fn new(program: PathBuf, working_dir: PathBuf) -> Self {
        let inner = Arc::new(HarperClientInner {
            state: Mutex::new(ClientState {
                program,
                working_dir,
                settings: Map::new(),
                process: None,
                ready: false,
                starts: 0,
                generation: 0,
                next_id: 1,
                next_ticket: 1,
                checks: BTreeMap::new(),
                requests: BTreeMap::new(),
                on_checked: None,
                on_failed: None,
            }),
        });
        Self {
            handle: Arc::new(HarperClientHandle { inner }),
        }
    }

    pub fn set_checked_handler(
        &self,
        handler: impl Fn(u64, Vec<GrammarFinding>) + Send + Sync + 'static,
    ) {
        let mut st = self
            .handle
            .inner
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        st.on_checked = Some(Arc::new(handler));
    }

    pub fn set_failed_handler(&self, handler: impl Fn(String) + Send + Sync + 'static) {
        let mut st = self
            .handle
            .inner
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        st.on_failed = Some(Arc::new(handler));
    }

    /// Updates `harper-ls` workspace/configuration settings; stops any running process so the next check restarts it.
    pub fn set_settings(&self, settings: Map<String, Value>) {
        let changed = {
            let mut st = self
                .handle
                .inner
                .state
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            if st.settings == settings {
                false
            } else {
                st.settings = settings;
                st.process.is_some()
            }
        };
        if changed {
            self.stop();
        }
    }

    pub fn settings(&self) -> Map<String, Value> {
        let st = self
            .handle
            .inner
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        st.settings.clone()
    }

    pub fn running(&self) -> bool {
        let st = self
            .handle
            .inner
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        st.process.is_some()
    }

    pub fn child_pid(&self) -> Option<u32> {
        let st = self
            .handle
            .inner
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        st.process.as_ref().map(|p| p.child.id())
    }

    pub fn starts(&self) -> usize {
        let st = self
            .handle
            .inner
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        st.starts
    }

    pub fn open_texts(&self) -> usize {
        let st = self
            .handle
            .inner
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        st.checks.values().filter(|c| c.opened).count()
    }

    /// Queues `text` for grammar checking, spawning `harper-ls` if not running. Returns its ticket ID.
    pub fn check(&self, text: impl Into<String>) -> u64 {
        let fail_cb = {
            let mut st = self
                .handle
                .inner
                .state
                .lock()
                .unwrap_or_else(|e| e.into_inner());
            let ticket = st.next_ticket;
            st.next_ticket += 1;
            st.checks.insert(
                ticket,
                PendingCheck {
                    text: text.into(),
                    uri: format!("untitled:hikari/{ticket}"),
                    opened: false,
                    findings: Vec::new(),
                    actions_pending: 0,
                },
            );
            if st.process.is_none() {
                let start_err = self.start_locked(&mut st);
                (ticket, start_err)
            } else {
                st.open_pending();
                (ticket, None)
            }
        };
        if let (ticket, Some((msg, Some(cb)))) = fail_cb {
            cb(msg);
            return ticket;
        }
        fail_cb.0
    }

    /// Cancels an in-flight ticket and closes its document on `harper-ls` if already opened.
    pub fn cancel(&self, ticket: u64) {
        let mut st = self
            .handle
            .inner
            .state
            .lock()
            .unwrap_or_else(|e| e.into_inner());
        if let Some(check) = st.checks.remove(&ticket)
            && check.opened
        {
            st.notify(
                "textDocument/didClose",
                json!({ "textDocument": { "uri": check.uri } }),
            );
        }
    }

    /// Stops `harper-ls` cleanly and drops all pending checks without emitting a failure.
    pub fn stop(&self) {
        self.handle.inner.stop();
    }

    fn start_locked(&self, st: &mut ClientState) -> Option<(String, Option<FailedHandler>)> {
        st.ready = false;
        st.starts += 1;
        st.generation += 1;
        let generation = st.generation;

        let mut cmd = Command::new(&st.program);
        hikari_tool_process::without_console(&mut cmd)
            .arg("--stdio")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::null());
        if !st.working_dir.as_os_str().is_empty() {
            cmd.current_dir(&st.working_dir);
        }

        let mut child = match cmd.spawn() {
            Ok(child) => child,
            Err(err) => {
                let msg = format!("harper-ls could not be started: {err}");
                let cb = st.fail_internal();
                return Some((msg, cb));
            }
        };

        let stdin = child.stdin.take().expect("piped stdin");
        let stdout = child.stdout.take().expect("piped stdout");
        let weak = Arc::downgrade(&self.handle.inner);
        let reader_handle = thread::Builder::new()
            .name(format!("hikari-harper-{generation}"))
            .spawn(move || {
                let mut reader = BufReader::new(stdout);
                loop {
                    match read_lsp_frame(&mut reader) {
                        Ok(Some(value)) => {
                            if !value.is_object() {
                                continue;
                            }
                            let (checked_event, failed_event) = {
                                let Some(shared) = weak.upgrade() else {
                                    break;
                                };
                                let mut guard =
                                    shared.state.lock().unwrap_or_else(|e| e.into_inner());
                                if guard.process.as_ref().map(|p| p.generation) != Some(generation)
                                {
                                    break;
                                }
                                guard.handle_message(value)
                            };
                            if let Some((ticket, findings, Some(cb))) = checked_event {
                                cb(ticket, findings);
                            }
                            if let Some((msg, Some(cb))) = failed_event {
                                cb(msg);
                                break;
                            }
                        }
                        Ok(None) => {
                            let failed_event = {
                                let Some(shared) = weak.upgrade() else {
                                    break;
                                };
                                let mut guard =
                                    shared.state.lock().unwrap_or_else(|e| e.into_inner());
                                if guard.process.as_ref().map(|p| p.generation) != Some(generation)
                                {
                                    None
                                } else {
                                    let cb = guard.fail_internal();
                                    Some(("harper-ls ended unexpectedly".to_owned(), cb))
                                }
                            };
                            if let Some((msg, Some(cb))) = failed_event {
                                cb(msg);
                            }
                            break;
                        }
                        Err(err) => {
                            let failed_event = {
                                let Some(shared) = weak.upgrade() else {
                                    break;
                                };
                                let mut guard =
                                    shared.state.lock().unwrap_or_else(|e| e.into_inner());
                                if guard.process.as_ref().map(|p| p.generation) != Some(generation)
                                {
                                    None
                                } else {
                                    let cb = guard.fail_internal();
                                    Some((err, cb))
                                }
                            };
                            if let Some((msg, Some(cb))) = failed_event {
                                cb(msg);
                            }
                            break;
                        }
                    }
                }
            })
            .ok();

        st.process = Some(ProcessHandle {
            generation,
            child,
            stdin,
            reader: reader_handle,
        });
        st.request(
            "initialize",
            json!({
                "processId": std::process::id(),
                "rootUri": Value::Null,
                "clientInfo": { "name": "HikariSub" },
                "capabilities": { "workspace": { "configuration": true } }
            }),
            0,
            None,
        );
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;

    #[test]
    fn rejects_oversized_content_length_before_allocating() {
        let frame = format!("Content-Length: {}\r\n\r\n", MAX_LSP_CONTENT_LENGTH + 1);
        let mut cursor = Cursor::new(frame.into_bytes());
        let err = read_lsp_frame(&mut cursor).expect_err("oversized content-length");
        assert!(err.contains("exceeds limit"), "{err}");
    }

    #[test]
    fn rejects_oversized_header_line() {
        let header = format!("X-Pad: {}\r\n\r\n", "a".repeat(MAX_LSP_HEADER_LINE + 64));
        let mut cursor = Cursor::new(header.into_bytes());
        let err = read_lsp_frame(&mut cursor).expect_err("oversized header line");
        assert!(err.contains("oversized"), "{err}");
    }

    #[test]
    fn rejects_too_many_headers() {
        let mut raw = String::new();
        for i in 0..=MAX_LSP_HEADER_COUNT {
            raw.push_str(&format!("X-H{i}: v\r\n"));
        }
        raw.push_str("Content-Length: 2\r\n\r\n{}");
        let mut cursor = Cursor::new(raw.into_bytes());
        let err = read_lsp_frame(&mut cursor).expect_err("too many headers");
        assert!(err.contains("too many"), "{err}");
    }
}
