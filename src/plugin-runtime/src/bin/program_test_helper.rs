#![forbid(unsafe_code)]

use std::env;
use std::fs;
use std::io::{self, BufRead, Read, Write};
use std::path::Path;
use std::process::ExitCode;
use std::thread;
use std::time::Duration;

use serde_json::{Value, json};

fn main() -> ExitCode {
    let args: Vec<String> = env::args().skip(1).collect();
    let Some(mode) = args.first().map(String::as_str) else {
        return ExitCode::from(1);
    };
    match mode {
        "echo" => {
            let mut buf = Vec::new();
            let _ = io::stdin().read_to_end(&mut buf);
            let _ = io::stdout().write_all(&buf);
            let _ = io::stdout().flush();
            let _ = io::stderr().write_all(b"a warning\n");
            let _ = io::stderr().flush();
            ExitCode::from(3)
        }
        "args" => {
            let mut out = io::stdout().lock();
            for arg in args.iter().skip(1) {
                let _ = writeln!(out, "{arg}");
            }
            let temp = env::var("TEMP").unwrap_or_else(|_| "unset".to_owned());
            let secret = env::var("HIKARI_TEST_SECRET").unwrap_or_else(|_| "unset".to_owned());
            let _ = writeln!(out, "TEMP={temp}");
            let _ = writeln!(out, "SECRET={secret}");
            let _ = out.flush();
            ExitCode::SUCCESS
        }
        "read" => {
            let Some(path) = args.get(1) else {
                return ExitCode::from(2);
            };
            if let Ok(allowed) = env::var("HIKARI_TEST_ALLOWED_READ") {
                let target = fs::canonicalize(Path::new(path)).ok();
                let permitted = env::split_paths(&allowed).any(|root| {
                    let canon_root = fs::canonicalize(&root).ok();
                    match (&target, &canon_root) {
                        (Some(t), Some(r)) => t.starts_with(r),
                        _ => false,
                    }
                });
                if !permitted {
                    return ExitCode::from(2);
                }
            }
            match fs::read(path) {
                Ok(bytes) => {
                    let _ = io::stdout().write_all(&bytes);
                    let _ = io::stdout().flush();
                    ExitCode::SUCCESS
                }
                Err(_) => ExitCode::from(2),
            }
        }
        "flood" => {
            let chunk = vec![b'x'; 64 * 1024];
            let mut out = io::stdout().lock();
            for _ in 0..32 {
                if out.write_all(&chunk).is_err() {
                    break;
                }
            }
            let _ = out.flush();
            ExitCode::SUCCESS
        }
        "noisy" => {
            let mut err = io::stderr().lock();
            for i in 0..50 {
                let _ = writeln!(err, "line {i}");
            }
            let _ = err.flush();
            ExitCode::SUCCESS
        }
        "sleep" => {
            for _ in 0..600 {
                thread::sleep(Duration::from_millis(50));
            }
            ExitCode::SUCCESS
        }
        "lines" => {
            let stdin = io::stdin();
            let mut out = io::stdout().lock();
            for line in stdin.lock().lines().map_while(Result::ok) {
                if writeln!(out, "got {line}").is_err() {
                    break;
                }
                let _ = out.flush();
            }
            ExitCode::SUCCESS
        }
        "rpc" => run_rpc_mode(args.get(1).map(String::as_str).unwrap_or("")),
        _ => ExitCode::from(1),
    }
}

fn send_json(out: &mut impl Write, val: &Value) {
    let _ = writeln!(out, "{val}");
    let _ = out.flush();
}

fn log_err(err: &mut impl Write, msg: &str) {
    let _ = writeln!(err, "{msg}");
    let _ = err.flush();
}

fn call_host(
    lines: &mut io::Lines<io::StdinLock<'_>>,
    out: &mut impl Write,
    next_id: &mut u64,
    method: &str,
    params: Value,
) -> Value {
    let id = *next_id;
    *next_id += 1;
    send_json(
        out,
        &json!({
            "jsonrpc": "2.0",
            "id": id,
            "method": method,
            "params": params,
        }),
    );
    for line in lines.by_ref().map_while(Result::ok) {
        if let Ok(v) = serde_json::from_str::<Value>(&line)
            && v.get("id").and_then(Value::as_u64) == Some(id)
        {
            return v;
        }
    }
    Value::Null
}

fn run_rpc_mode(variant: &str) -> ExitCode {
    if variant == "silent" {
        for _ in 0..200 {
            thread::sleep(Duration::from_millis(50));
        }
        return ExitCode::SUCCESS;
    }

    let stdin = io::stdin();
    let mut lines = stdin.lock().lines();
    let mut out = io::stdout().lock();
    let mut err = io::stderr().lock();
    let mut host_id = 1000u64;

    while let Some(Ok(line)) = lines.next() {
        let Ok(msg) = serde_json::from_str::<Value>(&line) else {
            continue;
        };
        let method = msg.get("method").and_then(Value::as_str).unwrap_or("");
        let id = msg.get("id").cloned();
        let params = msg.get("params").cloned().unwrap_or(Value::Null);

        match method {
            "initialize" => {
                log_err(&mut err, &format!("init {params}"));
                if let Some(id) = id {
                    send_json(
                        &mut out,
                        &json!({ "jsonrpc": "2.0", "id": id, "result": { "ok": true } }),
                    );
                }
                if variant == "early" {
                    let reply = call_host(
                        &mut lines,
                        &mut out,
                        &mut host_id,
                        "notify",
                        json!({ "text": "too soon" }),
                    );
                    log_err(&mut err, &format!("early {reply}"));
                }
            }
            "command" => {
                let cmd = params.get("command").and_then(Value::as_str).unwrap_or("");
                match cmd {
                    "hello" => {
                        let reply = call_host(
                            &mut lines,
                            &mut out,
                            &mut host_id,
                            "call",
                            json!({ "operation": "lines.list", "params": { "limit": 5 } }),
                        );
                        log_err(&mut err, &format!("call {reply}"));
                        if let Some(id) = id {
                            send_json(
                                &mut out,
                                &json!({
                                    "jsonrpc": "2.0",
                                    "id": id,
                                    "result": { "hello": params }
                                }),
                            );
                        }
                    }
                    "fail" => {
                        if let Some(id) = id {
                            send_json(
                                &mut out,
                                &json!({
                                    "jsonrpc": "2.0",
                                    "id": id,
                                    "error": { "code": -32000, "message": "it broke" }
                                }),
                            );
                        }
                    }
                    "subscribe" => {
                        let reply = call_host(
                            &mut lines,
                            &mut out,
                            &mut host_id,
                            "subscribe",
                            json!({ "event": "document.changed" }),
                        );
                        log_err(&mut err, &format!("subscribe {reply}"));
                        if let Some(id) = id {
                            send_json(
                                &mut out,
                                &json!({ "jsonrpc": "2.0", "id": id, "result": null }),
                            );
                        }
                    }
                    "edit" => {
                        let _ = call_host(
                            &mut lines,
                            &mut out,
                            &mut host_id,
                            "edit.begin",
                            json!({ "name": "Fix" }),
                        );
                        let end_reply =
                            call_host(&mut lines, &mut out, &mut host_id, "edit.end", json!({}));
                        log_err(&mut err, &format!("end {end_reply}"));
                        if let Some(id) = id {
                            send_json(
                                &mut out,
                                &json!({ "jsonrpc": "2.0", "id": id, "result": null }),
                            );
                        }
                    }
                    "bad" => {
                        let _ = writeln!(out, "not json rpc at all");
                        let _ = out.flush();
                    }
                    "count" => {
                        let reply = call_host(
                            &mut lines,
                            &mut out,
                            &mut host_id,
                            "call",
                            json!({ "operation": "lines.list", "params": {} }),
                        );
                        let list = reply
                            .get("result")
                            .and_then(|r| r.get("lines"))
                            .and_then(Value::as_array)
                            .cloned()
                            .unwrap_or_default();
                        let words: usize = list
                            .iter()
                            .filter_map(|row| row.get("text").and_then(Value::as_str))
                            .map(|t| t.split_whitespace().count())
                            .sum();
                        let _ = call_host(
                            &mut lines,
                            &mut out,
                            &mut host_id,
                            "notify",
                            json!({ "text": format!("{words} words in {} lines", list.len()) }),
                        );
                        if let Some(id) = id {
                            send_json(
                                &mut out,
                                &json!({ "jsonrpc": "2.0", "id": id, "result": { "words": words } }),
                            );
                        }
                    }
                    _ => {
                        if let Some(id) = id {
                            send_json(
                                &mut out,
                                &json!({
                                    "jsonrpc": "2.0",
                                    "id": id,
                                    "error": { "code": -32601, "message": "unknown command" }
                                }),
                            );
                        }
                    }
                }
            }
            "format.export" => {
                let count = params
                    .get("snapshot")
                    .and_then(|s| s.get("lines"))
                    .and_then(Value::as_array)
                    .map_or(0, Vec::len);
                if let Some(id) = id {
                    send_json(
                        &mut out,
                        &json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "result": { "bytes": format!("exported:{count}") }
                        }),
                    );
                }
            }
            "format.import" => {
                let path = params.get("path").and_then(Value::as_str).unwrap_or("");
                let b64 = params.get("bytes").and_then(Value::as_str).unwrap_or("");
                if let Some(id) = id {
                    send_json(
                        &mut out,
                        &json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "result": { "lines": [{ "text": format!("{path}:{b64}") }] }
                        }),
                    );
                }
            }
            "provider.complete" => {
                log_err(&mut err, &format!("complete {msg}"));
                if let Some(id) = id {
                    send_json(
                        &mut out,
                        &json!({
                            "jsonrpc": "2.0",
                            "id": id,
                            "result": [{ "label": "\\fad", "from": 1 }]
                        }),
                    );
                }
            }
            "provider.hover" => {
                let text = params.get("text").and_then(Value::as_str).unwrap_or("");
                let result = if text.is_empty() {
                    Value::Null
                } else {
                    json!({ "text": "Fade", "to": 4 })
                };
                if let Some(id) = id {
                    send_json(
                        &mut out,
                        &json!({ "jsonrpc": "2.0", "id": id, "result": result }),
                    );
                }
            }
            "event" | "panel" | "quick_pick" | "input_box" => {
                log_err(&mut err, &msg.to_string());
            }
            _ => {}
        }
    }
    ExitCode::SUCCESS
}
