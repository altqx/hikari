#![forbid(unsafe_code)]

use hikari_helper_framing::{Decoder, kind};
use hikari_plugin_host::harness::{HarnessArgs, run_plugin_tests};
use hikari_plugin_host::{DEFAULT_MEMORY_CAP_BYTES, ipc};
use hikari_plugin_protocol::manifest::TrustTier;
use hikari_plugin_protocol::wire::{HostReply, HostRequest, encode_request_frame};
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, ExitCode, Stdio};
use std::time::Instant;

fn ipc_roundtrip(
    stdin: &mut dyn Write,
    stdout: &mut dyn Read,
    req_id: u64,
    req: &HostRequest,
) -> Result<HostReply, String> {
    let frame = encode_request_frame(1, 1, req_id, req)
        .ok_or_else(|| "request frame exceeds MAX_PAYLOAD".to_owned())?;
    stdin.write_all(&frame).map_err(|e| e.to_string())?;
    stdin.flush().map_err(|e| e.to_string())?;

    let mut decoder = Decoder::new();
    let mut buf = [0u8; 4096];
    loop {
        let n = stdout.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            return Err("plugin host closed stdout unexpectedly".into());
        }
        decoder.feed(&buf[..n]);
        while let Some(frame) = decoder.take_frame() {
            if frame.header.kind == kind::TERMINAL && frame.header.request == req_id {
                return serde_json::from_slice(decoder.payload(&frame))
                    .map_err(|e| format!("bad reply json: {e}"));
            }
        }
        if decoder.failed() {
            return Err("corrupt reply frame from plugin host".into());
        }
    }
}

fn measure_per_plugin_memory(
    exe: &Path,
    wasm_pool: &[PathBuf],
    cache_dir: &Path,
    count: usize,
) -> Result<Value, String> {
    let mut children = Vec::with_capacity(count);
    let mut total_pss_kb = 0u64;
    let mut total_rss_kb = 0u64;
    let mut total_private_dirty_kb = 0u64;
    let mut max_hwm_kb = 0u64;
    let t0 = Instant::now();

    for idx in 0..count {
        let wasm = &wasm_pool[idx % wasm_pool.len()];
        let cwasm = cache_dir.join(format!("pool-{}.cwasm", idx % wasm_pool.len()));
        let mut child = Command::new(exe)
            .arg("--serve")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .map_err(|e| format!("spawn plugin host: {e}"))?;
        let mut stdin = child.stdin.take().unwrap();
        let mut stdout = child.stdout.take().unwrap();

        let load_req = HostRequest::Load {
            plugin_id: format!("bench.plugin.{idx}"),
            version: "1.0.0".into(),
            wasm_path: wasm.clone(),
            cwasm_path: Some(cwasm),
            plugin_dir: None,
            locale: "en".into(),
            tier: TrustTier::Restricted,
            settings_json: "{}".into(),
            memory_cap_bytes: DEFAULT_MEMORY_CAP_BYTES,
            background: false,
        };
        let reply = ipc_roundtrip(&mut stdin, &mut stdout, 1, &load_req)?;
        if !reply.ok {
            return Err(format!("load {idx} failed: {:?}", reply.error));
        }

        let stats = ipc_roundtrip(&mut stdin, &mut stdout, 2, &HostRequest::MemoryStats)?;
        if let Some(res) = stats.result {
            total_pss_kb += res.get("pss_kb").and_then(Value::as_u64).unwrap_or(0);
            total_rss_kb += res.get("rss_kb").and_then(Value::as_u64).unwrap_or(0);
            total_private_dirty_kb += res
                .get("private_dirty_kb")
                .and_then(Value::as_u64)
                .unwrap_or(0);
            max_hwm_kb = max_hwm_kb.max(res.get("vm_hwm_kb").and_then(Value::as_u64).unwrap_or(0));
        }
        children.push((child, stdin, stdout));
    }
    let start_ms = t0.elapsed().as_secs_f64() * 1000.0;

    for (mut child, mut stdin, mut stdout) in children {
        let _ = ipc_roundtrip(&mut stdin, &mut stdout, 3, &HostRequest::Shutdown);
        let _ = child.wait();
    }

    Ok(json!({
        "plugins": count,
        "total_pss_mib": (total_pss_kb as f64) / 1024.0,
        "total_private_dirty_mib": (total_private_dirty_kb as f64) / 1024.0,
        "total_rss_mib": (total_rss_kb as f64) / 1024.0,
        "max_process_hwm_mib": (max_hwm_kb as f64) / 1024.0,
        "start_ms": start_ms,
    }))
}

fn main() -> ExitCode {
    let args: Vec<String> = std::env::args().skip(1).collect();
    if args.is_empty() {
        eprintln!(
            "usage: hikari-plugin-host --serve [--bidirectional] | --test-plugin <dir> --script <jsonl> [--document <ass>] [--wasm <wasm>] [--timeout-ms <ms>] [--json] | --bench-memory <wasm...>"
        );
        return ExitCode::from(2);
    }

    match args[0].as_str() {
        "--serve" => {
            let bidirectional = args.iter().any(|a| a == "--bidirectional");
            match ipc::run_stdio_server(bidirectional) {
                Ok(()) => ExitCode::SUCCESS,
                Err(e) => {
                    eprintln!("hikari-plugin-host: {e}");
                    ExitCode::FAILURE
                }
            }
        }
        "--test-plugin" => {
            let mut h = HarnessArgs::default();
            let mut i = 1;
            if i < args.len() && !args[i].starts_with("--") {
                h.folder = PathBuf::from(&args[i]);
                i += 1;
            }
            while i < args.len() {
                match args[i].as_str() {
                    "--script" if i + 1 < args.len() => {
                        h.script = PathBuf::from(&args[i + 1]);
                        i += 2;
                    }
                    "--document" if i + 1 < args.len() => {
                        h.document = Some(PathBuf::from(&args[i + 1]));
                        i += 2;
                    }
                    "--wasm" if i + 1 < args.len() => {
                        h.wasm_override = Some(PathBuf::from(&args[i + 1]));
                        i += 2;
                    }
                    "--timeout-ms" if i + 1 < args.len() => {
                        if let Ok(ms) = args[i + 1].parse::<u64>() {
                            h.step_timeout_ms = ms;
                        }
                        i += 2;
                    }
                    "--json" => {
                        h.json = true;
                        i += 1;
                    }
                    other => {
                        h.problem = Some(format!("unknown argument: {other}"));
                        break;
                    }
                }
            }
            if h.problem.is_none()
                && (h.folder.as_os_str().is_empty() || h.script.as_os_str().is_empty())
            {
                h.problem =
                    Some("--test-plugin needs a plugin folder and --script <tests.jsonl>".into());
            }
            let mut stdout = std::io::stdout();
            let code = run_plugin_tests(&h, &mut stdout);
            ExitCode::from(code as u8)
        }
        "--bench-memory" => {
            let mut wasm_pool: Vec<PathBuf> = Vec::new();
            let mut counts: Vec<usize> = vec![1, 7, 15];
            let mut i = 1;
            while i < args.len() {
                if args[i] == "--counts" && i + 1 < args.len() {
                    counts = args[i + 1]
                        .split(',')
                        .filter_map(|s| s.trim().parse::<usize>().ok())
                        .collect();
                    i += 2;
                } else {
                    wasm_pool.push(PathBuf::from(&args[i]));
                    i += 1;
                }
            }
            if wasm_pool.is_empty() {
                eprintln!("--bench-memory requires at least one .wasm component path");
                return ExitCode::from(2);
            }
            let exe = match std::env::current_exe() {
                Ok(p) => p,
                Err(e) => {
                    eprintln!("current_exe: {e}");
                    return ExitCode::FAILURE;
                }
            };
            let cache_dir = std::env::temp_dir().join(format!(
                "hikari-plugin-host-bench-cache-{}",
                std::process::id()
            ));
            let _ = std::fs::remove_dir_all(&cache_dir);
            let mut rows = Vec::new();
            for count in counts {
                match measure_per_plugin_memory(&exe, &wasm_pool, &cache_dir, count) {
                    Ok(row) => rows.push(row),
                    Err(e) => {
                        eprintln!("bench-memory ({count}): {e}");
                        let _ = std::fs::remove_dir_all(&cache_dir);
                        return ExitCode::FAILURE;
                    }
                }
            }
            let _ = std::fs::remove_dir_all(&cache_dir);
            println!(
                "{}",
                serde_json::to_string_pretty(&json!({ "per_plugin": rows })).unwrap()
            );
            ExitCode::SUCCESS
        }
        other => {
            eprintln!("hikari-plugin-host: unknown mode {other}");
            ExitCode::from(2)
        }
    }
}
