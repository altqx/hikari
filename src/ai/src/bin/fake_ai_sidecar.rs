#![forbid(unsafe_code)]

use serde_json::{Map, Value, json};
use std::collections::HashMap;
use std::env;
use std::fs;
use std::io::{self, BufRead, BufReader, Write};
use std::process::{Command, Stdio};
use std::thread;
use std::time::Duration;

fn send(stdout: &mut io::BufWriter<io::StdoutLock<'_>>, message: &Value) {
    let line = serde_json::to_string(message).expect("json serialize");
    let _ = stdout.write_all(line.as_bytes());
    let _ = stdout.write_all(b"\n");
    let _ = stdout.flush();
}

fn respond(stdout: &mut io::BufWriter<io::StdoutLock<'_>>, id: &Value, result: Value) {
    send(
        stdout,
        &json!({
            "jsonrpc": "2.0",
            "id": id,
            "result": result,
        }),
    );
}

/// The sidecar's `checkedTranslate` (src/ai-sidecar/src/translate/run.ts).
fn translate_params_fault(params: &Value) -> Option<&'static str> {
    if !params.get("stream").is_some_and(Value::is_number) {
        return Some("needs a stream");
    }
    if !params
        .get("language")
        .and_then(Value::as_str)
        .is_some_and(|l| !l.trim().is_empty())
    {
        return Some("needs a language");
    }
    let is_model = |role: &str| {
        params
            .get("models")
            .and_then(|m| m.get(role))
            .is_some_and(|m| {
                m.get("providerId").is_some_and(Value::is_string)
                    && m.get("model").is_some_and(Value::is_string)
            })
    };
    if !is_model("translator") || !is_model("reviewer") {
        return Some("needs translator and reviewer models");
    }
    let lines_ok = params
        .get("lines")
        .and_then(Value::as_array)
        .is_some_and(|lines| {
            !lines.is_empty()
                && lines.iter().all(|l| {
                    l.get("key").is_some_and(Value::is_number)
                        && l.get("text").is_some_and(Value::is_string)
                        && l.get("start").is_some_and(Value::is_number)
                        && l.get("end").is_some_and(Value::is_number)
                        && l.get("speaker").is_none_or(Value::is_string)
                })
        });
    if !lines_ok {
        return Some("needs lines, each with a key, a text, a start and an end");
    }
    None
}

fn respond_error(
    stdout: &mut io::BufWriter<io::StdoutLock<'_>>,
    id: &Value,
    code: i32,
    message: &str,
    data: Option<Value>,
) {
    let mut err = Map::new();
    err.insert("code".to_owned(), json!(code));
    err.insert("message".to_owned(), json!(message));
    if let Some(d) = data {
        err.insert("data".to_owned(), d);
    }
    send(
        stdout,
        &json!({
            "jsonrpc": "2.0",
            "id": id,
            "error": Value::Object(err),
        }),
    );
}

fn spawn_sleeper(self_exe: &str) -> u32 {
    let mut cmd = Command::new(self_exe);
    cmd.args(["--mode", "sleep"])
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null());
    #[cfg(windows)]
    {
        use std::os::windows::process::CommandExt;
        cmd.creation_flags(0x0800_0000);
    }
    cmd.spawn().map(|c| c.id()).unwrap_or(0)
}

fn extract_user_text(request: &Value) -> String {
    let mut out = String::new();
    if let Some(messages) = request.get("messages").and_then(Value::as_array) {
        for msg in messages {
            if let Some(parts) = msg.get("parts").and_then(Value::as_array) {
                for part in parts {
                    if let Some(text) = part.get("text").and_then(Value::as_str) {
                        out.push_str(text);
                    }
                }
            }
        }
    }
    if let Some(start) = out.find("<line>") {
        let rest = &out[start + "<line>".len()..];
        if let Some(end) = rest.find("</line>") {
            return rest[..end].to_owned();
        }
    }
    out
}

struct FakeTurn {
    prompt_id: Value,
    say: String,
    calls: Vec<Value>,
    next: usize,
    reason: String,
    hang: bool,
    cancelled: bool,
    calling: bool,
}

fn send_session_update(
    stdout: &mut io::BufWriter<io::StdoutLock<'_>>,
    session: &str,
    update: Value,
) {
    send(
        stdout,
        &json!({
            "jsonrpc": "2.0",
            "method": "session/update",
            "params": {
                "sessionId": session,
                "update": update
            }
        }),
    );
}

fn keep_history(stdout: &mut io::BufWriter<io::StdoutLock<'_>>, session: &str, message: Value) {
    send_session_update(
        stdout,
        session,
        json!({
            "sessionUpdate": "history",
            "message": message
        }),
    );
}

fn finish_turn(
    stdout: &mut io::BufWriter<io::StdoutLock<'_>>,
    turns: &mut HashMap<String, FakeTurn>,
    session: &str,
    reason: &str,
) {
    let Some(turn) = turns.remove(session) else {
        return;
    };
    if !turn.say.is_empty() {
        keep_history(
            stdout,
            session,
            json!({
                "author": "assistant",
                "parts": [{ "type": "text", "text": turn.say }]
            }),
        );
    }
    respond(stdout, &turn.prompt_id, json!({ "stopReason": reason }));
}

fn advance_turn(
    stdout: &mut io::BufWriter<io::StdoutLock<'_>>,
    turns: &mut HashMap<String, FakeTurn>,
    session_calls: &mut HashMap<i64, String>,
    next_id: &mut i64,
    session: &str,
) {
    let cancelled = turns.get(session).is_some_and(|t| t.cancelled);
    if cancelled {
        finish_turn(stdout, turns, session, "cancelled");
        return;
    }
    let next_call = turns.get_mut(session).and_then(|turn| {
        if turn.next < turn.calls.len() {
            let call = turn.calls[turn.next].clone();
            turn.next += 1;
            let call_id = format!("c{}", turn.next);
            turn.calling = true;
            Some((call, call_id))
        } else {
            None
        }
    });
    if let Some((call, call_id)) = next_call {
        let op_name = call
            .get("operation")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_owned();
        let params = call.get("params").cloned().unwrap_or_else(|| json!({}));
        let title = op_name.replace('.', "_");
        let kind = if op_name == "document.apply" {
            "edit"
        } else {
            "other"
        };
        send_session_update(
            stdout,
            session,
            json!({
                "sessionUpdate": "tool_call",
                "toolCallId": call_id,
                "title": title,
                "kind": kind,
                "status": "in_progress",
                "rawInput": params
            }),
        );
        let mine = *next_id;
        *next_id += 1;
        session_calls.insert(mine, session.to_owned());
        if let Some(custom_method) = call.get("method").and_then(Value::as_str) {
            let mut p = if params.is_object() {
                params
            } else {
                json!({})
            };
            if let Some(obj) = p.as_object_mut() {
                obj.entry("sessionId").or_insert_with(|| json!(session));
            }
            send(
                stdout,
                &json!({
                    "jsonrpc": "2.0",
                    "id": mine,
                    "method": custom_method,
                    "params": p
                }),
            );
        } else {
            send(
                stdout,
                &json!({
                    "jsonrpc": "2.0",
                    "id": mine,
                    "method": "_hikari/api.call",
                    "params": {
                        "operation": op_name,
                        "params": params,
                        "session": session
                    }
                }),
            );
        }
        return;
    }
    let finish_info = turns
        .get(session)
        .and_then(|t| (!t.hang).then(|| t.reason.clone()));
    if let Some(reason) = finish_info {
        finish_turn(stdout, turns, session, &reason);
    }
}

fn scripted_reply(replies_path: &str, prompt: &str) -> Option<Value> {
    if replies_path.is_empty() {
        return None;
    }
    let text = fs::read_to_string(replies_path).ok()?;
    let val = serde_json::from_str::<Value>(&text).ok()?;
    val.get(prompt).cloned()
}

/// Reports its arguments and three variables, then echoes each line; a message whose params hold
/// `emit` prints that instead.
fn run_as_agent(args: &[String]) {
    let variable = |name: &str| env::var(name).unwrap_or_default();
    let stdout = io::stdout();
    let mut out = io::BufWriter::new(stdout.lock());
    send(
        &mut out,
        &json!({ "started": {
            "args": args,
            "folder": env::current_dir().unwrap_or_default(),
            "entry": variable("CLAUDE_CODE_ENTRYPOINT"),
            "secret": variable("HIKARI_TEST_SECRET"),
            "mcpToken": variable("HIKARI_MCP_TOKEN"),
            "inherited": variable("CARGO_MANIFEST_DIR"),
        } }),
    );
    for line in io::stdin().lines() {
        let Ok(message) = line.and_then(|line| Ok(serde_json::from_str::<Value>(&line)?)) else {
            break;
        };
        send(&mut out, message["params"].get("emit").unwrap_or(&message));
    }
}

fn main() {
    let raw_args: Vec<String> = env::args().collect();
    let self_exe = raw_args.first().cloned().unwrap_or_default();
    let mut args: Vec<String> = raw_args.iter().skip(1).cloned().collect();
    if args.len() == 1
        && !args[0].starts_with("--")
        && let Ok(contents) = fs::read_to_string(&args[0])
    {
        args = contents.split_whitespace().map(str::to_owned).collect();
    }

    if let Some(("agent", rest)) = args
        .split_first()
        .map(|(first, rest)| (first.as_str(), rest))
    {
        return run_as_agent(rest);
    }

    let mut mode = "ok".to_owned();
    let mut protocol_version: i64 = 1;
    let mut required_api: i64 = 1;
    let mut build_id = String::new();
    let mut replies_path = String::new();
    let mut i = 0;
    while i + 1 < args.len() {
        match args[i].as_str() {
            "--mode" => mode = args[i + 1].clone(),
            "--protocol" => protocol_version = args[i + 1].parse().unwrap_or(1),
            "--required-api" => required_api = args[i + 1].parse().unwrap_or(1),
            "--build-id" => build_id = args[i + 1].clone(),
            "--replies" => replies_path = args[i + 1].clone(),
            _ => {}
        }
        i += 2;
    }

    if mode == "sleep" {
        loop {
            thread::sleep(Duration::from_secs(3600));
        }
    }

    let stdin = io::stdin();
    let stdout_handle = io::stdout();
    let mut out = io::BufWriter::new(stdout_handle.lock());
    let mut reader = BufReader::new(stdin.lock());

    let mut init_params = Value::Null;
    let mut providers_set = Value::Null;
    let mut hanging: Vec<Value> = Vec::new();
    let mut waiting: HashMap<i64, Value> = HashMap::new();
    let mut relay_waiting: HashMap<i64, (Value, String)> = HashMap::new();
    let mut relay_bodies: HashMap<String, Vec<u8>> = HashMap::new();
    let mut relay_status: HashMap<String, i64> = HashMap::new();
    let mut next_id: i64 = 10_000;
    let mut ended_conversations: Vec<Value> = Vec::new();
    let mut mcp_clients: HashMap<String, String> = HashMap::new();
    let mut mcp_pending: HashMap<i64, (Value, Value)> = HashMap::new();
    let mut received: Vec<Value> = Vec::new();
    let mut turns: HashMap<String, FakeTurn> = HashMap::new();
    let mut compactions: HashMap<String, Vec<Value>> = HashMap::new();
    let mut session_calls: HashMap<i64, String> = HashMap::new();
    let mut line_buf = String::new();

    loop {
        line_buf.clear();
        let n = match reader.read_line(&mut line_buf) {
            Ok(n) => n,
            Err(_) => break,
        };
        if n == 0 {
            break;
        }
        let trimmed = line_buf.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(msg) = serde_json::from_str::<Value>(trimmed) else {
            continue;
        };

        let method = msg.get("method").and_then(Value::as_str);
        let id = msg.get("id");
        let params = msg.get("params").cloned().unwrap_or(Value::Null);

        if method.is_none() {
            if let Some(resp_id) = id.and_then(Value::as_i64) {
                if let Some(session) = session_calls.remove(&resp_id) {
                    received.push(json!({ "method": "answer", "params": msg }));
                    if let Some(turn) = turns.get_mut(&session) {
                        turn.calling = false;
                        let call_id = format!("c{}", turn.next);
                        let err = msg.get("error");
                        let res = msg.get("result");
                        let payload = err
                            .or(res)
                            .map(|v| serde_json::to_string(v).unwrap_or_default())
                            .unwrap_or_default();
                        send_session_update(
                            &mut out,
                            &session,
                            json!({
                                "sessionUpdate": "tool_call_update",
                                "toolCallId": call_id,
                                "status": if err.is_some() { "failed" } else { "completed" },
                                "content": [{
                                    "type": "content",
                                    "content": { "type": "text", "text": payload }
                                }]
                            }),
                        );
                        advance_turn(
                            &mut out,
                            &mut turns,
                            &mut session_calls,
                            &mut next_id,
                            &session,
                        );
                    }
                } else if let Some(orig_id) = waiting.remove(&resp_id) {
                    if let Some(err) = msg.get("error") {
                        send(
                            &mut out,
                            &json!({ "jsonrpc": "2.0", "id": orig_id, "error": err }),
                        );
                    } else {
                        respond(
                            &mut out,
                            &orig_id,
                            msg.get("result").cloned().unwrap_or(Value::Null),
                        );
                    }
                } else if let Some((orig_id, stream)) = relay_waiting.remove(&resp_id) {
                    let body = relay_bodies.remove(&stream).unwrap_or_default();
                    let status = relay_status.remove(&stream).unwrap_or(0);
                    if let Some(err) = msg.get("error") {
                        send(
                            &mut out,
                            &json!({ "jsonrpc": "2.0", "id": orig_id, "error": err }),
                        );
                    } else {
                        let parsed = serde_json::from_slice::<Value>(&body)
                            .unwrap_or_else(|_| json!({ "raw": String::from_utf8_lossy(&body) }));
                        respond(
                            &mut out,
                            &orig_id,
                            json!({
                                "status": status,
                                "body": parsed,
                                "models": parsed.get("models").cloned().unwrap_or_else(|| json!([])),
                            }),
                        );
                    }
                } else if let Some((orig_id, mcp_req_id)) = mcp_pending.remove(&resp_id) {
                    let reply_json = if let Some(err) = msg.get("error") {
                        json!({
                            "jsonrpc": "2.0",
                            "id": mcp_req_id,
                            "result": {
                                "isError": true,
                                "content": [{ "type": "text", "text": err.get("message").and_then(Value::as_str).unwrap_or("error") }]
                            }
                        })
                    } else {
                        let res = msg.get("result").cloned().unwrap_or(Value::Null);
                        json!({
                            "jsonrpc": "2.0",
                            "id": mcp_req_id,
                            "result": {
                                "content": [{ "type": "text", "text": serde_json::to_string(&res).unwrap_or_default() }]
                            }
                        })
                    };
                    respond(
                        &mut out,
                        &orig_id,
                        json!({
                            "reply": serde_json::to_string(&reply_json).unwrap_or_default(),
                            "status": 200,
                        }),
                    );
                }
            }
            continue;
        }

        let name = method.unwrap_or("");
        if name == "$/cancel_request" {
            if let Some(req_id) = params.get("requestId")
                && let Some(pos) = hanging.iter().position(|h| h == req_id)
            {
                let cancelled = hanging.remove(pos);
                respond_error(&mut out, &cancelled, -32800, "cancelled", None);
            }
            continue;
        }
        if name == "session/cancel" {
            received.push(json!({ "method": name, "params": params }));
            if let Some(session) = params.get("sessionId").and_then(Value::as_str) {
                let finish_now = if let Some(turn) = turns.get_mut(session) {
                    turn.cancelled = true;
                    !turn.calling
                } else {
                    false
                };
                if finish_now {
                    finish_turn(&mut out, &mut turns, session, "cancelled");
                }
            }
            if let Some(req_id) = id {
                respond(&mut out, req_id, Value::Null);
            }
            continue;
        }
        if name == "_hikari/http.response" {
            if let Some(stream) = params.get("stream").and_then(Value::as_str) {
                relay_status.insert(
                    stream.to_owned(),
                    params.get("status").and_then(Value::as_i64).unwrap_or(0),
                );
            }
            continue;
        }
        if name == "_hikari/http.data" {
            if let (Some(stream), Some(b64)) = (
                params.get("stream").and_then(Value::as_str),
                params.get("data").and_then(Value::as_str),
            ) && let Some(bytes) = hikari_base64::decode(b64.as_bytes())
            {
                relay_bodies
                    .entry(stream.to_owned())
                    .or_default()
                    .extend_from_slice(&bytes);
            }
            continue;
        }
        if name == "_hikari/mcp.closed" {
            if let Some(conn) = params.get("connection").and_then(Value::as_str) {
                mcp_clients.remove(conn);
            }
            continue;
        }

        let Some(req_id) = id else {
            continue;
        };

        if name != "received" && name != "initialize" && name != "init_params" {
            received.push(json!({ "method": name, "params": params }));
        }

        match name {
            "received" => {
                respond(&mut out, req_id, Value::Array(received.clone()));
            }
            "session/new" => {
                respond(
                    &mut out,
                    req_id,
                    json!({ "sessionId": params.get("sessionId").cloned().unwrap_or(Value::Null) }),
                );
            }
            "session/prompt" => {
                let session = params
                    .get("sessionId")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned();
                let prompt = params.get("prompt").cloned().unwrap_or_else(|| json!([]));
                let text = prompt
                    .as_array()
                    .and_then(|a| a.first())
                    .and_then(|p| p.get("text"))
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned();
                keep_history(
                    &mut out,
                    &session,
                    json!({ "author": "user", "parts": prompt }),
                );
                let mut turn = FakeTurn {
                    prompt_id: req_id.clone(),
                    say: String::new(),
                    calls: Vec::new(),
                    next: 0,
                    reason: "end_turn".to_owned(),
                    hang: false,
                    cancelled: false,
                    calling: false,
                };
                let script = if text.starts_with('{') {
                    serde_json::from_str::<Value>(&text).ok()
                } else {
                    scripted_reply(&replies_path, &text)
                };
                if let Some(s) = script.as_ref().filter(|v| v.is_object()) {
                    if let Some(marker) = s.get("crashUnless").and_then(Value::as_str) {
                        if !std::path::Path::new(marker).exists() {
                            let _ = fs::write(marker, b"crashed");
                            let _ = writeln!(io::stderr(), "fake sidecar: crashing mid-turn");
                            std::process::exit(3);
                        }
                        turn.say = "recovered".to_owned();
                    }
                    if let Some(say) = s.get("say").and_then(Value::as_str) {
                        turn.say = say.to_owned();
                    }
                    if let Some(calls) = s.get("calls").and_then(Value::as_array) {
                        turn.calls = calls.clone();
                    }
                    if let Some(reason) = s.get("reason").and_then(Value::as_str) {
                        turn.reason = reason.to_owned();
                    }
                    turn.hang = s.get("hang").is_some();
                    if let Some(compact) = s.get("compact").and_then(Value::as_array) {
                        compactions
                            .entry(session.clone())
                            .or_default()
                            .extend(compact.iter().cloned());
                    }
                    if let Some(usage) = s.get("usage") {
                        send_session_update(
                            &mut out,
                            &session,
                            json!({ "sessionUpdate": "usage", "usage": usage }),
                        );
                    }
                } else {
                    turn.say = format!("ok: {text}");
                }
                if !turn.say.is_empty() {
                    send_session_update(
                        &mut out,
                        &session,
                        json!({
                            "sessionUpdate": "agent_message_chunk",
                            "content": { "type": "text", "text": turn.say }
                        }),
                    );
                }
                if let Some(updates) = script
                    .as_ref()
                    .and_then(|s| s.get("updates"))
                    .and_then(Value::as_array)
                {
                    for update in updates {
                        send_session_update(&mut out, &session, update.clone());
                    }
                }
                turns.insert(session.clone(), turn);
                advance_turn(
                    &mut out,
                    &mut turns,
                    &mut session_calls,
                    &mut next_id,
                    &session,
                );
            }
            "_hikari/session.steer" => {
                let session = params
                    .get("sessionId")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let taken = turns
                    .get(session)
                    .is_some_and(|t| !t.cancelled && (t.calling || t.next < t.calls.len()));
                respond(&mut out, req_id, json!({ "taken": taken }));
            }
            "_hikari/session.compact" => {
                let session = params
                    .get("sessionId")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_owned();
                let entry = compactions.entry(session.clone()).or_default();
                let answer = if entry.is_empty() {
                    json!({ "result": { "compacted": false } })
                } else {
                    entry.remove(0)
                };
                if let Some(updates) = answer.get("updates").and_then(Value::as_array) {
                    for update in updates {
                        send_session_update(&mut out, &session, update.clone());
                    }
                }
                if let Some(err) = answer.get("error") {
                    send(
                        &mut out,
                        &json!({ "jsonrpc": "2.0", "id": req_id, "error": err }),
                    );
                } else {
                    respond(
                        &mut out,
                        req_id,
                        answer.get("result").cloned().unwrap_or(Value::Null),
                    );
                }
            }
            "_hikari/session.models" => {
                let session = params
                    .get("sessionId")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                if session == "models:claude" {
                    respond(
                        &mut out,
                        req_id,
                        json!({
                            "models": [
                                { "id": "sonnet", "name": "Sonnet" },
                                { "id": "opus", "name": "Opus" }
                            ]
                        }),
                    );
                } else if session != "models:hang" {
                    respond_error(&mut out, req_id, -32000, "signed out", None);
                }
            }
            "_hikari/session.close" => {
                if let Some(session) = params.get("sessionId").and_then(Value::as_str) {
                    turns.remove(session);
                }
                respond(&mut out, req_id, Value::Null);
            }
            "initialize" => {
                init_params = params;
                if mode == "hang-init" {
                    continue;
                }
                if mode == "crash-init" {
                    let _ = writeln!(io::stderr(), "fake sidecar: crashing during initialize");
                    std::process::exit(3);
                }
                if mode == "slow-init" {
                    thread::sleep(Duration::from_millis(80));
                }
                let mut versions = Map::new();
                versions.insert("runtime".to_owned(), json!("fake-rust"));
                if !build_id.is_empty() {
                    versions.insert("buildId".to_owned(), json!(build_id));
                }
                respond(
                    &mut out,
                    req_id,
                    json!({
                        "protocolVersion": protocol_version,
                        "requiredApiVersion": required_api,
                        "version": "1.2.3-fake",
                        "versions": Value::Object(versions),
                    }),
                );
            }
            "init_params" => {
                respond(&mut out, req_id, init_params.clone());
            }
            "echo" => {
                respond(&mut out, req_id, params);
            }
            "environment" => {
                let mut env_obj = Map::new();
                for (k, v) in env::vars() {
                    env_obj.insert(k, json!(v));
                }
                let cwd = env::current_dir()
                    .map(|p| p.to_string_lossy().replace('\\', "/"))
                    .unwrap_or_default();
                let mut tmp_created = String::new();
                if let Ok(tmp) = env::var("TMPDIR").or_else(|_| env::var("TEMP")) {
                    let probe = std::path::Path::new(&tmp).join("sidecar-probe.tmp");
                    if fs::write(&probe, b"ok").is_ok() {
                        tmp_created = probe.to_string_lossy().replace('\\', "/");
                    }
                }
                respond(
                    &mut out,
                    req_id,
                    json!({
                        "environment": Value::Object(env_obj),
                        "arguments": raw_args,
                        "cwd": cwd,
                        "tmpFile": tmp_created,
                    }),
                );
            }
            "garbage" => {
                let _ = out.write_all(b"this is not json\n");
                let _ = out.flush();
            }
            "crash" => {
                let msg = params
                    .as_str()
                    .unwrap_or("fake sidecar: crashing on request");
                let _ = writeln!(io::stderr(), "{msg}");
                std::process::exit(3);
            }
            "hang" => {
                hanging.push(req_id.clone());
            }
            "stderr" => {
                if let Some(s) = params.as_str() {
                    let _ = write!(io::stderr(), "{s}");
                    let _ = io::stderr().flush();
                }
                respond(&mut out, req_id, Value::Null);
            }
            "spawn" => {
                let pid = spawn_sleeper(&self_exe);
                respond(&mut out, req_id, json!({ "pid": pid }));
            }
            "api" | "_hikari/pluginTools.call" => {
                let method = if name == "api" {
                    "_hikari/api.call"
                } else {
                    name
                };
                let mine = next_id;
                next_id += 1;
                waiting.insert(mine, req_id.clone());
                send(
                    &mut out,
                    &json!({
                        "jsonrpc": "2.0",
                        "id": mine,
                        "method": method,
                        "params": params,
                    }),
                );
            }
            "notify" => {
                let method_name = params
                    .get("method")
                    .and_then(Value::as_str)
                    .unwrap_or("session/update")
                    .to_owned();
                let payload = params.get("payload").cloned().unwrap_or(params);
                send(
                    &mut out,
                    &json!({
                        "jsonrpc": "2.0",
                        "method": method_name,
                        "params": payload,
                    }),
                );
                respond(&mut out, req_id, Value::Null);
            }
            "_hikari/providers.set" => {
                providers_set = params;
                respond(&mut out, req_id, Value::Null);
            }
            "_hikari/mcpServers.set" => {
                respond(&mut out, req_id, json!({}));
                for server in params["servers"].as_array().into_iter().flatten() {
                    let mine = next_id;
                    next_id += 1;
                    send(
                        &mut out,
                        &json!({
                            "jsonrpc": "2.0",
                            "id": mine,
                            "method": "_hikari/mcpServers.status",
                            "params": {
                                "server": server["id"],
                                "state": "ready",
                                "tools": server["revision"],
                            },
                        }),
                    );
                }
            }
            "providers_seen" => {
                respond(&mut out, req_id, providers_set.clone());
            }
            "_hikari/conversation.end" => {
                ended_conversations.push(params);
                respond(&mut out, req_id, Value::Null);
            }
            "ended_conversations" => {
                respond(&mut out, req_id, Value::Array(ended_conversations.clone()));
            }
            "_hikari/models.list" => {
                let provider_id = params
                    .get("providerId")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                if mode == "relay-models" {
                    let base_url = providers_set
                        .get("providers")
                        .and_then(Value::as_array)
                        .and_then(|arr| {
                            arr.iter()
                                .find(|p| p.get("id").and_then(Value::as_str) == Some(provider_id))
                        })
                        .and_then(|p| p.get("baseUrl"))
                        .and_then(Value::as_str)
                        .unwrap_or("http://127.0.0.1:1/v1");
                    let mine = next_id;
                    next_id += 1;
                    let stream = format!("s-{mine}");
                    relay_waiting.insert(mine, (req_id.clone(), stream.clone()));
                    send(
                        &mut out,
                        &json!({
                            "jsonrpc": "2.0",
                            "id": mine,
                            "method": "_hikari/http.request",
                            "params": {
                                "stream": stream,
                                "target": { "kind": "provider", "id": provider_id },
                                "method": "GET",
                                "url": format!("{}/models", base_url.trim_end_matches('/')),
                                "headers": [["authorization", "Bearer hikari-key"]],
                            }
                        }),
                    );
                } else {
                    respond(
                        &mut out,
                        req_id,
                        json!({
                            "models": [{ "id": "b/model", "name": "B" }]
                        }),
                    );
                }
            }
            "_hikari/complete" => {
                let stream = params.get("stream").cloned().unwrap_or(json!(0));
                let provider_id = params
                    .get("providerId")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let req_obj = params.get("request").cloned().unwrap_or(Value::Null);
                let model = req_obj.get("model").and_then(Value::as_str).unwrap_or("");
                if model == "hang" {
                    hanging.push(req_id.clone());
                    continue;
                }
                if model == "fail-401" {
                    respond_error(
                        &mut out,
                        req_id,
                        -32010,
                        "bad key",
                        Some(
                            json!({ "kind": "unauthorized", "httpStatus": 401, "detail": "bad key" }),
                        ),
                    );
                    continue;
                }
                if model == "relay-echo" {
                    let base_url = providers_set
                        .get("providers")
                        .and_then(Value::as_array)
                        .and_then(|arr| {
                            arr.iter()
                                .find(|p| p.get("id").and_then(Value::as_str) == Some(provider_id))
                        })
                        .and_then(|p| p.get("baseUrl"))
                        .and_then(Value::as_str)
                        .unwrap_or("http://127.0.0.1:1/v1");
                    let mine = next_id;
                    next_id += 1;
                    let rstream = format!("r-{mine}");
                    relay_waiting.insert(mine, (req_id.clone(), rstream.clone()));
                    send(
                        &mut out,
                        &json!({
                            "jsonrpc": "2.0",
                            "id": mine,
                            "method": "_hikari/http.request",
                            "params": {
                                "stream": rstream,
                                "target": { "kind": "provider", "id": provider_id },
                                "method": "POST",
                                "url": format!("{}/complete", base_url.trim_end_matches('/')),
                                "headers": [["authorization", "Bearer hikari-key"]],
                                "body": hikari_base64::encode(serde_json::to_string(&req_obj).unwrap_or_default().as_bytes()),
                            }
                        }),
                    );
                    continue;
                }
                if model == "inline-upper" {
                    let text = extract_user_text(&req_obj).to_uppercase();
                    respond(
                        &mut out,
                        req_id,
                        json!({
                            "reason": "end",
                            "text": text,
                            "toolCalls": [],
                            "usage": { "inputTokens": 100, "outputTokens": 50 }
                        }),
                    );
                    continue;
                }
                if model == "inline-drop-tag" {
                    respond(
                        &mut out,
                        req_id,
                        json!({
                            "reason": "end",
                            "text": "PLAIN TEXT WITHOUT TAGS",
                            "toolCalls": [],
                            "usage": { "inputTokens": 10, "outputTokens": 5 }
                        }),
                    );
                    continue;
                }
                if model == "inline-fail-second" {
                    let text = extract_user_text(&req_obj);
                    if text.contains("FAIL") {
                        respond_error(
                            &mut out,
                            req_id,
                            -32010,
                            "rate limited",
                            Some(
                                json!({ "kind": "rateLimited", "httpStatus": 429, "detail": "rate limited" }),
                            ),
                        );
                    } else {
                        respond(
                            &mut out,
                            req_id,
                            json!({
                                "reason": "end",
                                "text": text.to_uppercase(),
                                "toolCalls": [],
                                "usage": { "inputTokens": 10, "outputTokens": 5 }
                            }),
                        );
                    }
                    continue;
                }
                if model == "cited-web" {
                    respond(
                        &mut out,
                        req_id,
                        json!({
                            "reason": "end",
                            "text": "Answer [1].",
                            "toolCalls": [],
                            "citations": [{
                                "index": 1,
                                "url": "https://example.com/1",
                                "title": "Example",
                                "quote": "Answer",
                                "start": 0,
                                "end": 6
                            }],
                            "searchSuggestions": "<div class=\"chip\">next</div>"
                        }),
                    );
                    continue;
                }
                if model == "cited-thai-emoji" {
                    let cited = |idx: i32, span: Option<(i32, i32)>| {
                        let mut c = Map::new();
                        c.insert("index".to_owned(), json!(idx));
                        c.insert(
                            "url".to_owned(),
                            json!(format!("https://example.com/{idx}")),
                        );
                        c.insert("title".to_owned(), json!(format!("T{idx}")));
                        c.insert("quote".to_owned(), json!(""));
                        if let Some((s, e)) = span {
                            c.insert("start".to_owned(), json!(s));
                            c.insert("end".to_owned(), json!(e));
                        }
                        Value::Object(c)
                    };
                    respond(
                        &mut out,
                        req_id,
                        json!({
                            "reason": "end",
                            "text": "ร้องโดย Aimer 🎤 [1] กับ LiSA [2].",
                            "toolCalls": [],
                            "citations": [
                                cited(1, Some((8, 16))),
                                cited(2, Some((25, 29))),
                                cited(3, Some((30, 99))),
                                cited(4, Some((15, 16))),
                                cited(5, Some((4, 2))),
                                cited(6, None),
                            ]
                        }),
                    );
                    continue;
                }
                if model == "approve" || model == "escalate" {
                    let text = if model == "approve" {
                        r#"Sure. {"decision": "approve"}"#
                    } else {
                        r#"{"decision": "escalate", "reason": "The user didn't ask for that."}"#
                    };
                    respond(
                        &mut out,
                        req_id,
                        json!({
                            "reason": "end",
                            "text": text,
                            "toolCalls": [],
                            "usage": { "inputTokens": 1_000_000, "outputTokens": 0 }
                        }),
                    );
                    continue;
                }
                if model == "echo-request" {
                    respond(
                        &mut out,
                        req_id,
                        json!({
                            "reason": "end",
                            "text": serde_json::to_string(&params).unwrap_or_default(),
                            "toolCalls": [],
                            "usage": { "inputTokens": 3, "outputTokens": 1 }
                        }),
                    );
                    continue;
                }
                send(
                    &mut out,
                    &json!({
                        "jsonrpc": "2.0",
                        "method": "session/update",
                        "params": {
                            "stream": stream,
                            "update": { "kind": "text", "text": "Hi" }
                        }
                    }),
                );
                respond(
                    &mut out,
                    req_id,
                    json!({
                        "reason": "end",
                        "text": "Hi",
                        "toolCalls": [],
                        "usage": {
                            "inputTokens": 3,
                            "outputTokens": 1,
                            "cachedInputTokens": 0,
                            "cacheWriteTokens": 2,
                            "cacheWriteHourTokens": 1
                        }
                    }),
                );
            }
            "_hikari/translate" => {
                if let Some(why) = translate_params_fault(&params) {
                    respond_error(
                        &mut out,
                        req_id,
                        -32602,
                        &format!("_hikari/translate {why}"),
                        None,
                    );
                    continue;
                }
                let stream = params.get("stream").cloned().unwrap_or(json!(0));
                let translator_model = params
                    .get("models")
                    .and_then(|m| m.get("translator"))
                    .and_then(|t| t.get("model"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                if translator_model == "hang" {
                    hanging.push(req_id.clone());
                    continue;
                }
                let lines = params
                    .get("lines")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                let source_lang = params
                    .get("sourceLanguage")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let total = lines.len();
                let mut out_lines = Vec::with_capacity(total);
                for item in &lines {
                    let key = item.get("key").and_then(Value::as_u64).unwrap_or(0);
                    let text = item.get("text").and_then(Value::as_str).unwrap_or("");
                    let translated = if source_lang.is_empty() {
                        text.to_uppercase()
                    } else {
                        format!("[{source_lang}] {}", text.to_uppercase())
                    };
                    out_lines.push(json!({
                        "key": key,
                        "text": translated,
                        "review": "approved",
                        "issues": []
                    }));
                }
                send(
                    &mut out,
                    &json!({
                        "jsonrpc": "2.0",
                        "method": "_hikari/translate.progress",
                        "params": {
                            "stream": stream,
                            "stage": "translate",
                            "done": total,
                            "total": total
                        }
                    }),
                );
                send(
                    &mut out,
                    &json!({
                        "jsonrpc": "2.0",
                        "method": "_hikari/translate.progress",
                        "params": {
                            "stream": stream,
                            "role": "translator",
                            "usage": { "inputTokens": total as i64 * 10, "outputTokens": total as i64 * 5 }
                        }
                    }),
                );
                respond(
                    &mut out,
                    req_id,
                    json!({
                        "lines": out_lines,
                        "modelsSeen": params.get("models").cloned().unwrap_or(Value::Null),
                    }),
                );
            }
            "_hikari/search.test" => {
                let chosen = params.get("service").and_then(Value::as_str).unwrap_or("");
                if chosen == "exa" {
                    respond_error(
                        &mut out,
                        req_id,
                        -32010,
                        "invalid key",
                        Some(
                            json!({ "kind": "unauthorized", "httpStatus": 401, "detail": "invalid key" }),
                        ),
                    );
                } else if chosen == "tavily" {
                    respond_error(
                        &mut out,
                        req_id,
                        -32010,
                        "plan limit exceeded",
                        Some(
                            json!({ "kind": "rateLimited", "httpStatus": 432, "detail": "plan limit exceeded" }),
                        ),
                    );
                } else {
                    respond(&mut out, req_id, Value::Null);
                }
            }
            "_hikari/mcp.message" => {
                let conn = params
                    .get("connection")
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let text = params.get("text").and_then(Value::as_str).unwrap_or("");
                let Ok(mcp_msg) = serde_json::from_str::<Value>(text) else {
                    let err_reply = json!({
                        "jsonrpc": "2.0",
                        "id": null,
                        "error": { "code": -32700, "message": "Parse error" }
                    });
                    respond(
                        &mut out,
                        req_id,
                        json!({
                            "reply": serde_json::to_string(&err_reply).unwrap_or_default(),
                            "status": 400
                        }),
                    );
                    continue;
                };
                let mcp_method = mcp_msg.get("method").and_then(Value::as_str).unwrap_or("");
                let mcp_id = mcp_msg.get("id").cloned();
                let mcp_params = mcp_msg.get("params").cloned().unwrap_or(Value::Null);
                if mcp_method == "initialize" {
                    let client_name = mcp_params
                        .get("clientInfo")
                        .and_then(|c| c.get("name"))
                        .and_then(Value::as_str)
                        .unwrap_or("MCP agent");
                    mcp_clients.insert(conn.to_owned(), client_name.to_owned());
                    let reply = json!({
                        "jsonrpc": "2.0",
                        "id": mcp_id,
                        "result": {
                            "protocolVersion": "2025-03-26",
                            "serverInfo": { "name": "HikariSub", "version": "1.0" },
                            "capabilities": { "tools": {} }
                        }
                    });
                    respond(
                        &mut out,
                        req_id,
                        json!({ "reply": serde_json::to_string(&reply).unwrap_or_default(), "status": 200 }),
                    );
                } else if mcp_method.starts_with("notifications/")
                    || mcp_method == "_hikari/mcp.configure"
                {
                    if mcp_method == "_hikari/mcp.configure" {
                        mcp_clients.insert(format!("cfg:{conn}"), mcp_params.to_string());
                    }
                    respond(&mut out, req_id, json!({ "status": 202 }));
                } else if mcp_method == "tools/call" {
                    let tool_name = mcp_params.get("name").and_then(Value::as_str).unwrap_or("");
                    if tool_name == "search_tools" {
                        let note = json!({
                            "jsonrpc": "2.0",
                            "method": "notifications/tools/list_changed"
                        });
                        send(
                            &mut out,
                            &json!({
                                "jsonrpc": "2.0",
                                "method": "_hikari/mcp.notify",
                                "params": {
                                    "connection": conn,
                                    "text": serde_json::to_string(&note).unwrap_or_default()
                                }
                            }),
                        );
                        let reply = json!({
                            "jsonrpc": "2.0",
                            "id": mcp_id,
                            "result": { "content": [{ "type": "text", "text": "{\"tools\":[]}" }], "structuredContent": { "tools": [] } }
                        });
                        respond(
                            &mut out,
                            req_id,
                            json!({ "reply": serde_json::to_string(&reply).unwrap_or_default(), "status": 200 }),
                        );
                        continue;
                    }
                    let op = if tool_name == "run_command" {
                        "commands.run".to_owned()
                    } else {
                        tool_name.replace('_', ".")
                    };
                    let tool_args = mcp_params
                        .get("arguments")
                        .cloned()
                        .unwrap_or_else(|| json!({}));
                    let client_name = mcp_clients
                        .get(conn)
                        .cloned()
                        .unwrap_or_else(|| "MCP agent".to_owned());
                    let mine = next_id;
                    next_id += 1;
                    mcp_pending.insert(mine, (req_id.clone(), mcp_id.unwrap_or(Value::Null)));
                    send(
                        &mut out,
                        &json!({
                            "jsonrpc": "2.0",
                            "id": mine,
                            "method": "_hikari/api.call",
                            "params": {
                                "operation": op,
                                "params": tool_args,
                                "mcp": {
                                    "connection": conn,
                                    "client": client_name
                                }
                            }
                        }),
                    );
                } else {
                    let config = params.get("config").cloned().or_else(|| {
                        mcp_clients
                            .get(&format!("cfg:{conn}"))
                            .and_then(|s| serde_json::from_str::<Value>(s).ok())
                    });
                    let mut result = json!({ "tools": [], "connection": conn });
                    if let Some(cfg) = config {
                        result["config"] = cfg;
                    }
                    let reply = json!({
                        "jsonrpc": "2.0",
                        "id": mcp_id,
                        "result": result
                    });
                    respond(
                        &mut out,
                        req_id,
                        json!({ "reply": serde_json::to_string(&reply).unwrap_or_default(), "status": 200 }),
                    );
                }
            }
            _ => {
                respond_error(&mut out, req_id, -32601, "unknown", None);
            }
        }
    }

    if mode == "ignore-eof" {
        loop {
            thread::sleep(Duration::from_secs(3600));
        }
    }
}
