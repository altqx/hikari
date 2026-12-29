#![forbid(unsafe_code)]

use serde_json::{Value as JsonValue, json};
use std::collections::BTreeMap;
use std::io::{self, BufRead, BufReader, Read, Write};

const MAX_HEADER_BYTES: usize = 4096;
const MAX_FRAME_BYTES: usize = 16 << 20;

fn read_frame(reader: &mut BufReader<io::StdinLock<'_>>) -> Option<String> {
    let mut length: Option<usize> = None;
    let mut line = Vec::new();
    let mut total_header = 0usize;
    loop {
        line.clear();
        let n = reader
            .take((MAX_HEADER_BYTES + 1) as u64)
            .read_until(b'\n', &mut line)
            .ok()?;
        if n == 0 {
            return None;
        }
        total_header = total_header.saturating_add(n);
        if total_header > MAX_HEADER_BYTES {
            return None;
        }
        let trimmed = String::from_utf8_lossy(&line);
        let trimmed = trimmed.trim();
        if trimmed.is_empty() {
            break;
        }
        if let Some((name, value)) = trimmed.split_at_checked(15)
            && name.eq_ignore_ascii_case("content-length:")
        {
            length = value.trim().parse::<usize>().ok();
        }
    }
    let len = length?;
    if len > MAX_FRAME_BYTES {
        return None;
    }
    let mut body = vec![0u8; len];
    reader.read_exact(&mut body).ok()?;
    String::from_utf8(body).ok()
}

fn send_frame(stdout: &mut io::StdoutLock<'_>, value: &JsonValue) {
    let body = serde_json::to_vec(value).expect("serialize frame");
    let _ = write!(stdout, "Content-Length: {}\r\n\r\n", body.len());
    let _ = stdout.write_all(&body);
    let _ = stdout.flush();
}

fn bads(text: &str) -> Vec<(usize, usize)> {
    let mut out = Vec::new();
    let mut line = 0usize;
    let mut units = 0usize;
    let bytes = text.as_bytes();
    let mut i = 0;
    while i < bytes.len() {
        if bytes[i..].starts_with(b"bad") {
            out.push((line, units));
        }
        let b = bytes[i];
        if b == b'\n' {
            line += 1;
            units = 0;
        } else if !(0x80..0xC0).contains(&b) {
            units += if b >= 0xF0 { 2 } else { 1 };
        }
        i += 1;
    }
    out
}

fn range_json(line: usize, from: usize, to_line: usize, to: usize) -> JsonValue {
    json!({
        "start": { "line": line, "character": from },
        "end": { "line": to_line, "character": to }
    })
}

fn bad_diagnostic(line: usize, units: usize) -> JsonValue {
    json!({
        "code": "Bad",
        "message": "Avoid bad",
        "range": range_json(line, units, line, units + 3),
        "severity": 2,
        "source": "fake"
    })
}

fn bad_diagnostics(text: &str) -> JsonValue {
    JsonValue::Array(
        bads(text)
            .into_iter()
            .map(|(line, units)| bad_diagnostic(line, units))
            .collect(),
    )
}

fn code_actions(uri: &str, text: &str, line: usize) -> JsonValue {
    let mut actions = Vec::new();
    for (at, units) in bads(text) {
        if at != line {
            continue;
        }
        let diag = json!([bad_diagnostic(at, units)]);
        actions.push(json!({
            "diagnostics": diag,
            "edit": { "changes": { uri: [{ "newText": "good", "range": range_json(at, units, at, units + 3) }] } },
            "isPreferred": true,
            "kind": "quickfix",
            "title": "Use good"
        }));
        actions.push(json!({
            "diagnostics": diag,
            "edit": { "changes": { uri: [{ "newText": "", "range": range_json(at, units, at + 1, 0) }] } },
            "kind": "quickfix",
            "title": "Across lines"
        }));
        actions.push(json!({
            "diagnostics": diag,
            "edit": { "changes": { uri: [{ "newText": "x", "range": range_json(at, 0, at, 1) }] } },
            "kind": "quickfix",
            "title": "Into the start"
        }));
        actions.push(json!({
            "command": { "command": "fake.fix", "title": "Run" },
            "diagnostics": diag,
            "kind": "quickfix",
            "title": "Run a command"
        }));
    }
    JsonValue::Array(actions)
}

fn main() {
    let variant = std::env::args().nth(1).unwrap_or_default();
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut reader = BufReader::new(stdin.lock());
    let mut out = stdout.lock();
    let mut texts: BTreeMap<String, String> = BTreeMap::new();

    while let Some(body) = read_frame(&mut reader) {
        let Ok(msg) = serde_json::from_str::<JsonValue>(&body) else {
            continue;
        };
        let method = msg.get("method").and_then(JsonValue::as_str).unwrap_or("");
        let id = msg.get("id").cloned().unwrap_or(JsonValue::Null);
        let params = msg.get("params").cloned().unwrap_or(JsonValue::Null);

        match method {
            "initialize" => {
                eprintln!("init {body}");
                send_frame(
                    &mut out,
                    &json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "capabilities": {
                                "textDocumentSync": 1,
                                "hoverProvider": true,
                                "codeActionProvider": true,
                                "completionProvider": { "triggerCharacters": ["\\"] }
                            }
                        }
                    }),
                );
            }
            "initialized" => {
                send_frame(
                    &mut out,
                    &json!({
                        "jsonrpc": "2.0",
                        "id": "c1",
                        "method": "workspace/configuration",
                        "params": { "items": [{ "section": "style" }, {}] }
                    }),
                );
                send_frame(
                    &mut out,
                    &json!({
                        "jsonrpc": "2.0",
                        "method": "window/logMessage",
                        "params": { "type": 3, "message": "ready" }
                    }),
                );
                send_frame(
                    &mut out,
                    &json!({
                        "jsonrpc": "2.0",
                        "method": "window/showMessage",
                        "params": { "type": 1, "message": "look" }
                    }),
                );
            }
            "" => {
                eprintln!("answer {body}");
            }
            "textDocument/didOpen" | "textDocument/didChange" => {
                let td = params.get("textDocument").unwrap_or(&JsonValue::Null);
                let uri = td.get("uri").and_then(JsonValue::as_str).unwrap_or("");
                let version = td.get("version").and_then(JsonValue::as_i64).unwrap_or(0);
                let text = if method == "textDocument/didOpen" {
                    td.get("text").and_then(JsonValue::as_str).unwrap_or("")
                } else {
                    params
                        .get("contentChanges")
                        .and_then(JsonValue::as_array)
                        .and_then(|a| a.first())
                        .and_then(|c| c.get("text"))
                        .and_then(JsonValue::as_str)
                        .unwrap_or("")
                };
                texts.insert(uri.to_owned(), text.to_owned());
                let kind = if method == "textDocument/didOpen" {
                    "open"
                } else {
                    "change"
                };
                let one_line = text.replace('\n', "\\n");
                eprintln!("{kind} {uri} {version} {one_line}");
                if variant == "crash" {
                    std::process::exit(3);
                }
                send_frame(
                    &mut out,
                    &json!({
                        "jsonrpc": "2.0",
                        "method": "textDocument/publishDiagnostics",
                        "params": {
                            "uri": uri,
                            "version": version,
                            "diagnostics": bad_diagnostics(text)
                        }
                    }),
                );
            }
            "textDocument/completion" => {
                let uri = params
                    .get("textDocument")
                    .and_then(|t| t.get("uri"))
                    .and_then(JsonValue::as_str)
                    .unwrap_or("");
                let line = params
                    .get("position")
                    .and_then(|p| p.get("line"))
                    .and_then(JsonValue::as_u64)
                    .unwrap_or(0) as usize;
                let character = params
                    .get("position")
                    .and_then(|p| p.get("character"))
                    .and_then(JsonValue::as_u64)
                    .unwrap_or(0) as usize;
                let trigger = params
                    .get("context")
                    .and_then(|c| c.get("triggerCharacter"))
                    .and_then(JsonValue::as_str)
                    .unwrap_or("");
                eprintln!("complete {uri} {line} {character} '{trigger}'");
                send_frame(
                    &mut out,
                    &json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "isIncomplete": false,
                            "items": [
                                { "label": "zebra", "sortText": "2", "detail": "a word" },
                                {
                                    "label": "\\fad",
                                    "sortText": "1",
                                    "insertTextFormat": 2,
                                    "textEdit": {
                                        "newText": "\\fad(${1:200})",
                                        "range": range_json(line, character.saturating_sub(1), line, character)
                                    }
                                },
                                {
                                    "label": "far",
                                    "textEdit": {
                                        "newText": "far",
                                        "range": range_json(line + 1, 0, line + 1, 0)
                                    }
                                }
                            ]
                        }
                    }),
                );
            }
            "textDocument/hover" => {
                let line = params
                    .get("position")
                    .and_then(|p| p.get("line"))
                    .and_then(JsonValue::as_u64)
                    .unwrap_or(0) as usize;
                let character = params
                    .get("position")
                    .and_then(|p| p.get("character"))
                    .and_then(JsonValue::as_u64)
                    .unwrap_or(0) as usize;
                send_frame(
                    &mut out,
                    &json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": {
                            "contents": {
                                "kind": "markdown",
                                "value": format!("hover at {character}")
                            },
                            "range": range_json(line, 0, line, 3)
                        }
                    }),
                );
            }
            "textDocument/codeAction" => {
                let uri = params
                    .get("textDocument")
                    .and_then(|t| t.get("uri"))
                    .and_then(JsonValue::as_str)
                    .unwrap_or("");
                let line = params
                    .get("range")
                    .and_then(|r| r.get("start"))
                    .and_then(|s| s.get("line"))
                    .and_then(JsonValue::as_u64)
                    .unwrap_or(0) as usize;
                eprintln!("actions {uri} {line}");
                let text = texts.get(uri).map(String::as_str).unwrap_or("");
                send_frame(
                    &mut out,
                    &json!({
                        "jsonrpc": "2.0",
                        "id": id,
                        "result": code_actions(uri, text, line)
                    }),
                );
            }
            "textDocument/didClose" => {
                let uri = params
                    .get("textDocument")
                    .and_then(|t| t.get("uri"))
                    .and_then(JsonValue::as_str)
                    .unwrap_or("");
                eprintln!("close {uri}");
            }
            "shutdown" => {
                eprintln!("shutdown");
                send_frame(
                    &mut out,
                    &json!({ "jsonrpc": "2.0", "id": id, "result": null }),
                );
            }
            "exit" => break,
            _ => {}
        }
    }
}
