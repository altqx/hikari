use serde_json::{Map, Value as JsonValue};
use std::collections::BTreeMap;
use std::io::{BufRead, BufReader, Read, Write};
use std::path::PathBuf;
use std::process::{Child, ChildStdin, Command, Stdio};
use std::sync::{Arc, Mutex, PoisonError, Weak};
use std::thread;
use std::time::Duration;

const HEADER_END: &[u8] = b"\r\n\r\n";
const MAX_HEADER_BYTES: usize = 4096;
const MAX_ERROR_LINE: usize = 4096;
const READ_CHUNK_CAP: usize = 64 * 1024;

pub const METHOD_NOT_FOUND: i32 = -32601;
pub const GONE: i32 = -32099;

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct LspLimits {
    pub max_frame: usize,
    pub shutdown_ms: u64,
}

impl Default for LspLimits {
    fn default() -> Self {
        Self {
            max_frame: 64 << 20,
            shutdown_ms: 2_000,
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct LspFailure {
    pub code: i32,
    pub message: String,
}

#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LspProcessSpec {
    pub program: PathBuf,
    pub args: Vec<String>,
    pub env: Vec<(String, String)>,
    pub cwd: Option<PathBuf>,
}

pub type LspAnswer = Box<dyn FnOnce(Result<JsonValue, LspFailure>) + Send + 'static>;
pub type LspHandler =
    Arc<dyn Fn(&str, &JsonValue) -> Result<JsonValue, LspFailure> + Send + Sync + 'static>;
pub type NotificationCallback = Arc<dyn Fn(&str, &JsonValue) + Send + Sync + 'static>;
pub type ErrorLineCallback = Arc<dyn Fn(&str) + Send + Sync + 'static>;
pub type EndedCallback = Arc<dyn Fn(bool, &str) + Send + Sync + 'static>;

#[derive(Default)]
pub struct LspCallbacks {
    pub handler: Option<LspHandler>,
    pub on_notification: Option<NotificationCallback>,
    pub on_error_line: Option<ErrorLineCallback>,
    pub on_ended: Option<EndedCallback>,
}

struct ConnectionState {
    limits: LspLimits,
    child: Option<Child>,
    stdin: Option<ChildStdin>,
    callbacks: LspCallbacks,
    pending: BTreeMap<i64, LspAnswer>,
    next_id: i64,
    stopping: bool,
    done: bool,
    killed: bool,
}

struct ConnectionInner {
    state: Mutex<ConnectionState>,
}

impl ConnectionInner {
    fn lock(&self) -> std::sync::MutexGuard<'_, ConnectionState> {
        self.state.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn send(&self, mut message: Map<String, JsonValue>) {
        message.insert("jsonrpc".to_owned(), JsonValue::String("2.0".to_owned()));
        let Ok(body) = serde_json::to_vec(&JsonValue::Object(message)) else {
            return;
        };
        let header = format!("Content-Length: {}\r\n\r\n", body.len());
        let mut st = self.lock();
        if st.done {
            return;
        }
        if let Some(ref mut stdin) = st.stdin {
            let _ = stdin.write_all(header.as_bytes());
            let _ = stdin.write_all(&body);
            let _ = stdin.flush();
        }
    }

    fn close_stdin(&self) {
        self.lock().stdin = None;
    }

    fn kill_child(&self) {
        let mut st = self.lock();
        st.killed = true;
        st.stdin = None;
        if let Some(ref mut child) = st.child {
            let _ = child.kill();
        }
    }

    fn finish(&self, crashed: bool, why: String) {
        let (pending, on_ended) = {
            let mut st = self.lock();
            if st.done {
                return;
            }
            st.done = true;
            st.stdin = None;
            let pending = std::mem::take(&mut st.pending);
            let on_ended = st.callbacks.on_ended.clone();
            (pending, on_ended)
        };
        for (_, answer) in pending {
            answer(Err(LspFailure {
                code: GONE,
                message: "the language server ended".to_owned(),
            }));
        }
        if let Some(cb) = on_ended {
            cb(crashed, &why);
        }
    }

    fn fail(&self, why: String) {
        self.kill_child();
        self.finish(true, why);
    }

    fn on_message(&self, message: Map<String, JsonValue>) {
        let id = message.get("id").cloned().unwrap_or(JsonValue::Null);
        let method = message
            .get("method")
            .and_then(JsonValue::as_str)
            .unwrap_or("");
        if method.is_empty() {
            let Some(req_id) = id.as_i64() else {
                return;
            };
            let answer = self.lock().pending.remove(&req_id);
            let Some(answer) = answer else {
                return;
            };
            if let Some(err) = message.get("error").and_then(JsonValue::as_object) {
                let code = err.get("code").and_then(JsonValue::as_i64).unwrap_or(0) as i32;
                let msg = err
                    .get("message")
                    .and_then(JsonValue::as_str)
                    .unwrap_or("")
                    .to_owned();
                answer(Err(LspFailure { code, message: msg }));
            } else {
                answer(Ok(message
                    .get("result")
                    .cloned()
                    .unwrap_or(JsonValue::Null)));
            }
            return;
        }
        let params = message.get("params").cloned().unwrap_or(JsonValue::Null);
        if id.is_null() {
            let cb = self.lock().callbacks.on_notification.clone();
            if let Some(cb) = cb {
                cb(method, &params);
            }
            return;
        }
        let handler = self.lock().callbacks.handler.clone();
        let result = match handler {
            Some(h) => h(method, &params),
            None => Err(LspFailure {
                code: METHOD_NOT_FOUND,
                message: "Unknown method".to_owned(),
            }),
        };
        let mut resp = Map::new();
        resp.insert("id".to_owned(), id);
        match result {
            Ok(val) => {
                resp.insert("result".to_owned(), val);
            }
            Err(failure) => {
                let mut err = Map::new();
                err.insert("code".to_owned(), JsonValue::from(failure.code));
                err.insert("message".to_owned(), JsonValue::String(failure.message));
                resp.insert("error".to_owned(), JsonValue::Object(err));
            }
        }
        self.send(resp);
    }
}

fn find_header_end(buf: &[u8]) -> Option<usize> {
    buf.windows(HEADER_END.len()).position(|w| w == HEADER_END)
}

fn parse_content_length(header: &[u8]) -> Option<usize> {
    let mut length = None;
    for line in header.split(|&b| b == b'\n') {
        let trimmed = String::from_utf8_lossy(line);
        let trimmed = trimmed.trim();
        if trimmed.len() >= 15 && trimmed[..15].eq_ignore_ascii_case("content-length:") {
            let val = trimmed[15..].trim();
            length = val.parse::<usize>().ok();
        }
    }
    length
}

fn read_stdout_loop(
    weak: Weak<ConnectionInner>,
    mut stdout: impl Read,
    stderr_thread: Option<thread::JoinHandle<()>>,
) {
    let max_frame = match weak.upgrade() {
        Some(inner) => inner.lock().limits.max_frame,
        None => return,
    };
    let mut buf: Vec<u8> = Vec::new();
    let mut chunk = vec![0u8; 8192];
    loop {
        let n = match stdout.read(&mut chunk) {
            Ok(0) => break,
            Ok(n) => n,
            Err(_) => break,
        };
        let Some(inner) = weak.upgrade() else {
            return;
        };
        buf.extend_from_slice(&chunk[..n]);
        loop {
            if inner.lock().done {
                return;
            }
            let Some(header_end) = find_header_end(&buf) else {
                if buf.len() > MAX_HEADER_BYTES {
                    inner.fail("it sent a header without an end".to_owned());
                    return;
                }
                break;
            };
            if header_end > MAX_HEADER_BYTES {
                inner.fail("it sent a header without an end".to_owned());
                return;
            }
            let Some(length) = parse_content_length(&buf[..header_end]) else {
                inner.fail("it sent a message without a length".to_owned());
                return;
            };
            if length > max_frame {
                inner.fail(format!("it sent a message larger than {max_frame} bytes"));
                return;
            }
            let body_start = header_end + HEADER_END.len();
            let Some(frame_end) = body_start.checked_add(length) else {
                inner.fail(format!("it sent a message larger than {max_frame} bytes"));
                return;
            };
            if buf.len() < frame_end {
                let remaining = frame_end - buf.len();
                let reserve = remaining.min(READ_CHUNK_CAP);
                buf.reserve(reserve);
                break;
            }
            let parsed = serde_json::from_slice::<JsonValue>(&buf[body_start..frame_end]);
            buf.drain(..frame_end);
            match parsed {
                Ok(JsonValue::Object(obj)) => inner.on_message(obj),
                _ => {
                    inner.fail("it sent a message that isn’t a JSON object".to_owned());
                    return;
                }
            }
        }
    }

    let Some(inner) = weak.upgrade() else {
        return;
    };
    let (stopping, killed, exit_status) = {
        let mut st = inner.lock();
        let status = st.child.as_mut().and_then(|c| c.wait().ok());
        (st.stopping, st.killed, status)
    };
    if let Some(handle) = stderr_thread {
        let _ = handle.join();
    }
    if stopping || killed {
        inner.finish(false, String::new());
    } else {
        let why = match exit_status.and_then(|s| s.code()) {
            Some(code) => format!("it ended with exit code {code}"),
            None => "it crashed or couldn’t start".to_owned(),
        };
        inner.finish(true, why);
    }
}

fn read_stderr_loop(weak: Weak<ConnectionInner>, stderr: impl Read) {
    let mut reader = BufReader::new(stderr);
    let mut line_buf = Vec::new();
    loop {
        line_buf.clear();
        let mut limited = (&mut reader).take((MAX_ERROR_LINE + 1) as u64);
        match limited.read_until(b'\n', &mut line_buf) {
            Ok(0) => break,
            Ok(_) => {
                let Some(inner) = weak.upgrade() else {
                    return;
                };
                if inner.lock().done {
                    return;
                }
                let text = String::from_utf8_lossy(&line_buf);
                let trimmed = text.trim();
                if !trimmed.is_empty()
                    && let Some(cb) = inner.lock().callbacks.on_error_line.clone()
                {
                    cb(trimmed);
                }
            }
            Err(_) => break,
        }
    }
}

pub struct LspConnection {
    inner: Arc<ConnectionInner>,
}

impl LspConnection {
    pub fn spawn(
        spec: &LspProcessSpec,
        limits: LspLimits,
        callbacks: LspCallbacks,
    ) -> Result<Self, String> {
        let mut cmd = Command::new(&spec.program);
        hikari_tool_process::without_console(&mut cmd)
            .args(&spec.args)
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::piped());
        if let Some(ref cwd) = spec.cwd {
            cmd.current_dir(cwd);
        }
        for (k, v) in &spec.env {
            cmd.env(k, v);
        }
        let mut child = cmd
            .spawn()
            .map_err(|e| format!("could not start {}: {e}", spec.program.display()))?;
        let stdin = child.stdin.take();
        let stdout = child
            .stdout
            .take()
            .ok_or_else(|| "missing stdout pipe".to_owned())?;
        let stderr = child
            .stderr
            .take()
            .ok_or_else(|| "missing stderr pipe".to_owned())?;

        let inner = Arc::new(ConnectionInner {
            state: Mutex::new(ConnectionState {
                limits,
                child: Some(child),
                stdin,
                callbacks,
                pending: BTreeMap::new(),
                next_id: 1,
                stopping: false,
                done: false,
                killed: false,
            }),
        });

        let weak_err = Arc::downgrade(&inner);
        let stderr_thread = thread::Builder::new()
            .name("hk-lsp-stderr".to_owned())
            .spawn(move || read_stderr_loop(weak_err, stderr))
            .ok();
        let weak_out = Arc::downgrade(&inner);
        let _ = thread::Builder::new()
            .name("hk-lsp-stdout".to_owned())
            .spawn(move || read_stdout_loop(weak_out, stdout, stderr_thread));

        Ok(Self { inner })
    }

    pub fn running(&self) -> bool {
        let st = self.inner.lock();
        !st.done && st.child.is_some()
    }

    pub fn request(&self, method: &str, params: JsonValue, answer: LspAnswer) -> i64 {
        let (id, rejected) = {
            let mut st = self.inner.lock();
            let id = st.next_id;
            st.next_id += 1;
            if st.done {
                (id, Some(answer))
            } else {
                st.pending.insert(id, answer);
                (id, None)
            }
        };
        if let Some(answer) = rejected {
            answer(Err(LspFailure {
                code: GONE,
                message: "the language server ended".to_owned(),
            }));
            return id;
        }
        let mut msg = Map::new();
        msg.insert("id".to_owned(), JsonValue::from(id));
        msg.insert("method".to_owned(), JsonValue::String(method.to_owned()));
        msg.insert("params".to_owned(), params);
        self.inner.send(msg);
        id
    }

    pub fn cancel(&self, id: i64) {
        let answer = self.inner.lock().pending.remove(&id);
        if answer.is_some() {
            let mut params = Map::new();
            params.insert("id".to_owned(), JsonValue::from(id));
            self.notify("$/cancelRequest", JsonValue::Object(params));
        }
    }

    pub fn notify(&self, method: &str, params: JsonValue) {
        let mut msg = Map::new();
        msg.insert("method".to_owned(), JsonValue::String(method.to_owned()));
        msg.insert("params".to_owned(), params);
        self.inner.send(msg);
    }

    pub fn shutdown(&self) {
        let (should_send, shutdown_ms, id) = {
            let mut st = self.inner.lock();
            if st.done || st.stopping {
                return;
            }
            st.stopping = true;
            let id = st.next_id;
            st.next_id += 1;
            let weak = Arc::downgrade(&self.inner);
            st.pending.insert(
                id,
                Box::new(move |_| {
                    if let Some(inner) = weak.upgrade() {
                        let mut msg = Map::new();
                        msg.insert("method".to_owned(), JsonValue::String("exit".to_owned()));
                        msg.insert("params".to_owned(), JsonValue::Null);
                        inner.send(msg);
                        inner.close_stdin();
                    }
                }),
            );
            (true, st.limits.shutdown_ms, id)
        };
        if should_send {
            let mut msg = Map::new();
            msg.insert("id".to_owned(), JsonValue::from(id));
            msg.insert(
                "method".to_owned(),
                JsonValue::String("shutdown".to_owned()),
            );
            msg.insert("params".to_owned(), JsonValue::Null);
            self.inner.send(msg);

            let weak = Arc::downgrade(&self.inner);
            let _ = thread::Builder::new()
                .name("hk-lsp-shutdown".to_owned())
                .spawn(move || {
                    thread::sleep(Duration::from_millis(shutdown_ms));
                    if let Some(inner) = weak.upgrade()
                        && !inner.lock().done
                    {
                        inner.kill_child();
                    }
                });
        }
    }

    pub fn kill(&self) {
        {
            let mut st = self.inner.lock();
            st.stopping = true;
        }
        self.inner.kill_child();
    }

    pub fn detach_callbacks(&self) {
        let mut st = self.inner.lock();
        st.callbacks.on_notification = None;
        st.callbacks.on_ended = None;
        st.callbacks.handler = None;
    }

    pub fn set_on_ended(&self, cb: EndedCallback) {
        self.inner.lock().callbacks.on_ended = Some(cb);
    }
}

impl Drop for LspConnection {
    fn drop(&mut self) {
        let mut child = {
            let mut st = self.inner.lock();
            st.done = true;
            st.stopping = true;
            st.callbacks = LspCallbacks::default();
            st.pending.clear();
            st.stdin = None;
            st.child.take()
        };
        if let Some(ref mut c) = child {
            let _ = c.kill();
            let _ = c.wait();
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::io::Cursor;
    use std::sync::Mutex;

    fn run_reader_with(bytes: Vec<u8>, max_frame: usize) -> Option<(bool, String)> {
        let ended: Arc<Mutex<Option<(bool, String)>>> = Arc::new(Mutex::new(None));
        let ended_c = ended.clone();
        let inner = Arc::new(ConnectionInner {
            state: Mutex::new(ConnectionState {
                limits: LspLimits {
                    max_frame,
                    shutdown_ms: 100,
                },
                child: None,
                stdin: None,
                callbacks: LspCallbacks {
                    handler: None,
                    on_notification: None,
                    on_error_line: None,
                    on_ended: Some(Arc::new(move |crashed, why| {
                        *ended_c.lock().unwrap() = Some((crashed, why.to_owned()));
                    })),
                },
                pending: BTreeMap::new(),
                next_id: 1,
                stopping: false,
                done: false,
                killed: false,
            }),
        });
        read_stdout_loop(Arc::downgrade(&inner), Cursor::new(bytes), None);
        ended.lock().unwrap().clone()
    }

    #[test]
    fn oversized_content_length_fails_without_allocating_frame() {
        let input = b"Content-Length: 999999999999\r\n\r\n{}".to_vec();
        let (crashed, why) = run_reader_with(input, 1024).expect("should fail");
        assert!(crashed);
        assert!(why.contains("larger than 1024"), "got: {why}");
    }

    #[test]
    fn oversized_header_without_terminator_fails() {
        let input = vec![b'A'; MAX_HEADER_BYTES + 64];
        let (crashed, why) = run_reader_with(input, 1024).expect("should fail");
        assert!(crashed);
        assert!(why.contains("header without an end"), "got: {why}");
    }

    #[test]
    fn oversized_header_with_late_terminator_fails() {
        let mut input = vec![b'A'; MAX_HEADER_BYTES + 16];
        input.extend_from_slice(b"\r\n\r\n{}");
        let (crashed, why) = run_reader_with(input, 1024).expect("should fail");
        assert!(crashed);
        assert!(why.contains("header without an end"), "got: {why}");
    }

    #[test]
    fn missing_content_length_fails() {
        let input = b"X-Other: 1\r\n\r\n{}".to_vec();
        let (crashed, why) = run_reader_with(input, 1024).expect("should fail");
        assert!(crashed);
        assert!(why.contains("without a length"), "got: {why}");
    }

    #[test]
    fn non_object_json_frame_fails() {
        let input = b"Content-Length: 2\r\n\r\n[]".to_vec();
        let (crashed, why) = run_reader_with(input, 1024).expect("should fail");
        assert!(crashed);
        assert!(why.contains("JSON object"), "got: {why}");
    }
}
