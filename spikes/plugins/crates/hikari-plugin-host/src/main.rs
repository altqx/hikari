use hikari_helper_framing::{Decoder, Header, encode, kind};
use hikari_plugin_host::i18n::Catalog;
use hikari_plugin_host::wit::hikari::plugin::types::{ApiError, Tier};
use hikari_plugin_host::{
    DEFAULT_MEMORY_CAP_BYTES, HostCallbacks, HostError, NoopCallbacks, SharedEngine, ipc,
    read_proc_memory_kb,
};
use serde_json::{Value, json};
use std::io::{Read, Write};
use std::path::{Path, PathBuf};
use std::process::{Command, Stdio};
use std::time::{Duration, Instant};

struct BenchCallbacks {
    lines_json: String,
    settings: std::collections::HashMap<String, String>,
    problems_count: std::sync::Arc<std::sync::atomic::AtomicUsize>,
}

impl HostCallbacks for BenchCallbacks {
    fn api_call(&mut self, operation: &str, params_json: &str) -> Result<String, ApiError> {
        match operation {
            "documents.list" => Ok(r#"{"documents":[{"document":1}]}"#.into()),
            "styles.list" => Ok(r#"{"styles":[{"name":"Default","fontname":"Arial"}]}"#.into()),
            "lines.list" => {
                let params: Value = serde_json::from_str(params_json).unwrap_or(Value::Null);
                let offset = params.get("offset").and_then(Value::as_u64).unwrap_or(0);
                if offset == 0 {
                    Ok(self.lines_json.clone())
                } else {
                    Ok(r#"{"revision":1,"lines":[]}"#.into())
                }
            }
            "problems.set" => {
                if let Ok(v) = serde_json::from_str::<Value>(params_json)
                    && let Some(arr) = v.get("problems").and_then(Value::as_array)
                {
                    self.problems_count
                        .store(arr.len(), std::sync::atomic::Ordering::Relaxed);
                }
                Ok(r#"{"ok":true}"#.into())
            }
            "problems.clear" => {
                self.problems_count
                    .store(0, std::sync::atomic::Ordering::Relaxed);
                Ok(r#"{"ok":true}"#.into())
            }
            other => Err(ApiError {
                code: "unknown_op".into(),
                message: other.into(),
                data_json: None,
            }),
        }
    }

    fn setting_get(&mut self, id: &str) -> Option<String> {
        self.settings.get(id).cloned()
    }
}

fn spawn_and_measure_per_plugin(
    exe: &Path,
    wasm_paths: &[PathBuf],
    cwasm_paths: &[PathBuf],
) -> Result<Value, String> {
    let mut children = Vec::new();
    let mut total_pss_kb = 0u64;
    let mut total_rss_kb = 0u64;
    let mut total_private_dirty_kb = 0u64;
    let mut max_hwm_kb = 0u64;
    let start_all = Instant::now();

    for (idx, (wasm, cwasm)) in wasm_paths.iter().zip(cwasm_paths.iter()).enumerate() {
        let mut child = Command::new(exe)
            .arg("--serve")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .map_err(|e| format!("spawn failed: {e}"))?;
        let mut stdin = child.stdin.take().unwrap();
        let mut stdout = child.stdout.take().unwrap();
        let req = json!({
            "op": "load",
            "plugin_id": format!("p{idx}"),
            "wasm_path": wasm,
            "cwasm_path": cwasm,
        });
        let reply = ipc_roundtrip(&mut stdin, &mut stdout, 1, &req)?;
        if !reply.get("ok").and_then(Value::as_bool).unwrap_or(false) {
            return Err(format!("load p{idx} failed: {reply}"));
        }
        let stats = ipc_roundtrip(&mut stdin, &mut stdout, 2, &json!({ "op": "memory_stats" }))?;
        if let Some(res) = stats.get("result") {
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
    let elapsed_ms = start_all.elapsed().as_secs_f64() * 1000.0;

    for (mut child, mut stdin, mut stdout) in children {
        let _ = ipc_roundtrip(&mut stdin, &mut stdout, 3, &json!({ "op": "shutdown" }));
        let _ = child.wait();
    }

    Ok(json!({
        "count": wasm_paths.len(),
        "total_pss_kb": total_pss_kb,
        "total_rss_kb": total_rss_kb,
        "total_private_dirty_kb": total_private_dirty_kb,
        "max_process_hwm_kb": max_hwm_kb,
        "total_start_ms": elapsed_ms,
    }))
}

fn spawn_and_measure_shared(
    exe: &Path,
    wasm_paths: &[PathBuf],
    cwasm_paths: &[PathBuf],
) -> Result<Value, String> {
    let start_all = Instant::now();
    let mut child = Command::new(exe)
        .arg("--serve")
        .stdin(Stdio::piped())
        .stdout(Stdio::piped())
        .stderr(Stdio::inherit())
        .spawn()
        .map_err(|e| format!("spawn failed: {e}"))?;
    let mut stdin = child.stdin.take().unwrap();
    let mut stdout = child.stdout.take().unwrap();

    for (idx, (wasm, cwasm)) in wasm_paths.iter().zip(cwasm_paths.iter()).enumerate() {
        let req = json!({
            "op": "load",
            "plugin_id": format!("p{idx}"),
            "wasm_path": wasm,
            "cwasm_path": cwasm,
        });
        let reply = ipc_roundtrip(&mut stdin, &mut stdout, idx as u64 + 1, &req)?;
        if !reply.get("ok").and_then(Value::as_bool).unwrap_or(false) {
            return Err(format!("shared load p{idx} failed: {reply}"));
        }
    }
    let elapsed_ms = start_all.elapsed().as_secs_f64() * 1000.0;
    let stats = ipc_roundtrip(&mut stdin, &mut stdout, 999, &json!({ "op": "memory_stats" }))?;
    let _ = ipc_roundtrip(&mut stdin, &mut stdout, 1000, &json!({ "op": "shutdown" }));
    let _ = child.wait();
    let res = stats.get("result").cloned().unwrap_or(Value::Null);
    Ok(json!({
        "count": wasm_paths.len(),
        "total_pss_kb": res.get("pss_kb").and_then(Value::as_u64).unwrap_or(0),
        "total_rss_kb": res.get("rss_kb").and_then(Value::as_u64).unwrap_or(0),
        "total_private_dirty_kb": res.get("private_dirty_kb").and_then(Value::as_u64).unwrap_or(0),
        "vm_hwm_kb": res.get("vm_hwm_kb").and_then(Value::as_u64).unwrap_or(0),
        "total_start_ms": elapsed_ms,
    }))
}

fn ipc_roundtrip(
    stdin: &mut impl Write,
    stdout: &mut impl Read,
    req_id: u64,
    body: &Value,
) -> Result<Value, String> {
    let payload = serde_json::to_vec(body).map_err(|e| e.to_string())?;
    let header = Header {
        kind: kind::REQUEST,
        code: 0,
        session: 1,
        run: 1,
        request: req_id,
    };
    let frame = encode(&header, &payload).ok_or_else(|| "frame too large".to_owned())?;
    stdin.write_all(&frame).map_err(|e| e.to_string())?;
    stdin.flush().map_err(|e| e.to_string())?;

    let mut decoder = Decoder::new();
    let mut buf = [0u8; 4096];
    loop {
        let n = stdout.read(&mut buf).map_err(|e| e.to_string())?;
        if n == 0 {
            return Err("unexpected EOF from host".into());
        }
        decoder.feed(&buf[..n]);
        if let Some(decoded) = decoder.take_frame() {
            return serde_json::from_slice(decoder.payload(&decoded)).map_err(|e| e.to_string());
        }
        if decoder.failed() {
            return Err("malformed IPC frame".into());
        }
    }
}

fn run_bench(wasm_dir: &Path, cache_dir: &Path) -> Result<(), String> {
    std::fs::create_dir_all(cache_dir).map_err(|e| e.to_string())?;
    let probes_wasm = wasm_dir.join("hikari_plugin_test_probes.wasm");
    let ass_tags_wasm = wasm_dir.join("hikari_plugin_ass_tags.wasm");
    let glossary_wasm = wasm_dir.join("hikari_plugin_glossary.wasm");

    let engine = SharedEngine::new().map_err(|e| e.to_string())?;

    let t0 = Instant::now();
    let probes_comp = engine.compile_file(&probes_wasm).map_err(|e| e.to_string())?;
    let probes_cold_ms = t0.elapsed().as_secs_f64() * 1000.0;

    let t0 = Instant::now();
    let ass_tags_comp = engine.compile_file(&ass_tags_wasm).map_err(|e| e.to_string())?;
    let ass_tags_cold_ms = t0.elapsed().as_secs_f64() * 1000.0;

    let t0 = Instant::now();
    let glossary_comp = engine.compile_file(&glossary_wasm).map_err(|e| e.to_string())?;
    let glossary_cold_ms = t0.elapsed().as_secs_f64() * 1000.0;

    let probes_cwasm = cache_dir.join("probes.cwasm");
    let ass_tags_cwasm = cache_dir.join("ass_tags.cwasm");
    let glossary_cwasm = cache_dir.join("glossary.cwasm");
    engine
        .save_cwasm(&probes_comp, &probes_cwasm)
        .map_err(|e| e.to_string())?;
    engine
        .save_cwasm(&ass_tags_comp, &ass_tags_cwasm)
        .map_err(|e| e.to_string())?;
    engine
        .save_cwasm(&glossary_comp, &glossary_cwasm)
        .map_err(|e| e.to_string())?;

    let t0 = Instant::now();
    let probes_cached = engine.load_cwasm(&probes_cwasm).map_err(|e| e.to_string())?;
    let probes_cached_ms = t0.elapsed().as_secs_f64() * 1000.0;

    let t0 = Instant::now();
    let ass_tags_cached = engine.load_cwasm(&ass_tags_cwasm).map_err(|e| e.to_string())?;
    let ass_tags_cached_ms = t0.elapsed().as_secs_f64() * 1000.0;

    let t0 = Instant::now();
    let glossary_cached = engine.load_cwasm(&glossary_cwasm).map_err(|e| e.to_string())?;
    let glossary_cached_ms = t0.elapsed().as_secs_f64() * 1000.0;

    // 1. Call latency: ping & api_ping (1000 iterations)
    let mut probes_inst = engine
        .instantiate(
            &probes_cached,
            DEFAULT_MEMORY_CAP_BYTES,
            Catalog::default(),
            Box::new(BenchCallbacks {
                lines_json: r#"{"revision":1,"lines":[]}"#.into(),
                settings: Default::default(),
                problems_count: std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            }),
        )
        .map_err(|e| e.to_string())?;
    probes_inst
        .init("probes", "1.0.0", "en", Tier::Restricted, "{}")
        .map_err(|e| e.to_string())?;

    let iters = 1_000u32;
    let t0 = Instant::now();
    for _ in 0..iters {
        probes_inst
            .run_command("ping", "{}", "{}")
            .map_err(|e| e.to_string())?;
    }
    let ping_us = t0.elapsed().as_secs_f64() * 1_000_000.0 / f64::from(iters);

    let t0 = Instant::now();
    for _ in 0..iters {
        probes_inst
            .run_command("api_ping", "{}", "{}")
            .map_err(|e| e.to_string())?;
    }
    let api_ping_us = t0.elapsed().as_secs_f64() * 1_000_000.0 / f64::from(iters);

    // 2. 2000-node widget tree render + validation latency (100 iterations)
    let t0 = Instant::now();
    for _ in 0..100 {
        probes_inst
            .run_command("render_widgets", r#"{"mode":"ok_2000"}"#, "{}")
            .map_err(|e| e.to_string())?;
    }
    let widget_2000_us = t0.elapsed().as_secs_f64() * 1_000_000.0 / 100.0;

    // 3. WASI isolation probe
    let wasi_probe = probes_inst
        .run_command("probe_wasi", "{}", "{}")
        .map_err(|e| e.to_string())?;

    // 4. Widget limit enforcement probes
    let mut widget_checks = serde_json::Map::new();
    for mode in [
        "ok_2000",
        "over_nodes",
        "ok_depth",
        "over_depth",
        "ok_rows",
        "over_rows",
        "ok_draw",
        "over_draw",
        "cycle",
        "dup_id",
        "bad_choice",
    ] {
        let res = probes_inst.run_command("render_widgets", &json!({ "mode": mode }).to_string(), "{}");
        widget_checks.insert(
            mode.into(),
            json!({ "ok": res.is_ok(), "detail": res.err().map(|e| e.to_string()) }),
        );
    }

    // 5. ass-tags completion & hover latency (1000 iterations)
    let ass_tags_dir = PathBuf::from("plugins/ass-tags");
    let mut ass_tags_inst = engine
        .instantiate(
            &ass_tags_cached,
            DEFAULT_MEMORY_CAP_BYTES,
            Catalog::load_plugin_locale(&ass_tags_dir, "en"),
            Box::new(BenchCallbacks {
                lines_json: r#"{"revision":1,"lines":[]}"#.into(),
                settings: Default::default(),
                problems_count: std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0)),
            }),
        )
        .map_err(|e| e.to_string())?;
    ass_tags_inst
        .init("ass-tags", "1.0.0", "en", Tier::Restricted, "{}")
        .map_err(|e| e.to_string())?;

    let t0 = Instant::now();
    for _ in 0..iters {
        ass_tags_inst
            .provide_completion(r#"{"text":"{\\fa}","offset":4}"#)
            .map_err(|e| e.to_string())?;
    }
    let ass_complete_us = t0.elapsed().as_secs_f64() * 1_000_000.0 / f64::from(iters);

    let t0 = Instant::now();
    for _ in 0..iters {
        ass_tags_inst
            .provide_hover(r#"{"text":"{\\pos(10,20)}hi","offset":3}"#)
            .map_err(|e| e.to_string())?;
    }
    let ass_hover_us = t0.elapsed().as_secs_f64() * 1_000_000.0 / f64::from(iters);

    // 6. glossary check on 5000-line document
    let mut lines = Vec::with_capacity(5000);
    for i in 1..=5000 {
        let text = if i % 25 == 0 {
            format!("Line {i}: sora met konoha at the shrine.")
        } else {
            format!("Line {i}: ordinary dialogue with no glossary issues.")
        };
        lines.push(json!({ "id": i, "text": text, "comment": false }));
    }
    let lines_json = json!({ "revision": 1, "lines": lines }).to_string();
    let mut settings = std::collections::HashMap::new();
    settings.insert(
        "terms".into(),
        json!(["sora -> Sora", "konoha -> Konoha"]).to_string(),
    );
    settings.insert("match-case".into(), "true".into());
    settings.insert("severity".into(), r#""warning""#.into());

    let glossary_dir = PathBuf::from("plugins/glossary");
    let problems_found = std::sync::Arc::new(std::sync::atomic::AtomicUsize::new(0));
    let mut glossary_inst = engine
        .instantiate(
            &glossary_cached,
            DEFAULT_MEMORY_CAP_BYTES,
            Catalog::load_plugin_locale(&glossary_dir, "en"),
            Box::new(BenchCallbacks {
                lines_json,
                settings,
                problems_count: std::sync::Arc::clone(&problems_found),
            }),
        )
        .map_err(|e| e.to_string())?;
    let t0 = Instant::now();
    glossary_inst
        .init("glossary", "1.0.0", "en", Tier::Restricted, "{}")
        .map_err(|e| e.to_string())?;
    let glossary_5k_ms = t0.elapsed().as_secs_f64() * 1000.0;
    let glossary_5k_problems = problems_found.load(std::sync::atomic::Ordering::Relaxed);

    // 7. Memory cap trap (16 MiB cap on OOM probe)
    let mut oom_inst = engine
        .instantiate(
            &probes_cached,
            16 * 1024 * 1024,
            Catalog::default(),
            Box::new(NoopCallbacks),
        )
        .map_err(|e| e.to_string())?;
    let oom_res = oom_inst.run_command("oom", "{}", "{}");
    let oom_trapped = matches!(oom_res, Err(HostError::MemoryLimitExceeded(_)) | Err(HostError::Trapped(_)));
    let oom_peak_mb = oom_inst.peak_memory_bytes() as f64 / (1024.0 * 1024.0);

    // 8. Stop trap latency via epoch interruption (dedicated engine so ticker doesn't affect others)
    let stop_engine = SharedEngine::new().map_err(|e| e.to_string())?;
    let stop_comp = stop_engine
        .load_cwasm(&probes_cwasm)
        .map_err(|e| e.to_string())?;
    let mut stop_inst = stop_engine
        .instantiate(
            &stop_comp,
            DEFAULT_MEMORY_CAP_BYTES,
            Catalog::default(),
            Box::new(NoopCallbacks),
        )
        .map_err(|e| e.to_string())?;
    let ticker_engine = stop_engine.clone();
    let (stop_tx, stop_rx) = std::sync::mpsc::channel();
    let ticker = std::thread::spawn(move || {
        std::thread::sleep(Duration::from_millis(50));
        let sent_at = Instant::now();
        ticker_engine.increment_epoch();
        let _ = stop_tx.send(sent_at);
    });
    let stop_res = stop_inst.run_command("spin", "{}", "{}");
    let stopped_at = Instant::now();
    let _ = ticker.join();
    let stop_sent_at = stop_rx.recv().map_err(|e| e.to_string())?;
    let stop_latency_us = stopped_at
        .saturating_duration_since(stop_sent_at)
        .as_secs_f64()
        * 1_000_000.0;
    let stop_trapped = matches!(stop_res, Err(HostError::Stopped));

    // 9. Per-plugin process vs Shared host process for N = 1, 5, 15 plugins + IPC ping latency
    let exe = std::env::current_exe().map_err(|e| e.to_string())?;
    let ipc_ping_us = {
        let mut child = Command::new(&exe)
            .arg("--serve")
            .stdin(Stdio::piped())
            .stdout(Stdio::piped())
            .stderr(Stdio::inherit())
            .spawn()
            .map_err(|e| format!("spawn failed: {e}"))?;
        let mut stdin = child.stdin.take().unwrap();
        let mut stdout = child.stdout.take().unwrap();
        let _ = ipc_roundtrip(
            &mut stdin,
            &mut stdout,
            1,
            &json!({ "op": "load", "plugin_id": "p0", "wasm_path": &probes_wasm, "cwasm_path": &probes_cwasm }),
        )?;
        let t0 = Instant::now();
        for i in 0..500u64 {
            let _ = ipc_roundtrip(
                &mut stdin,
                &mut stdout,
                10 + i,
                &json!({ "op": "run_command", "plugin_id": "p0", "id": "ping" }),
            )?;
        }
        let us = t0.elapsed().as_secs_f64() * 1_000_000.0 / 500.0;
        let _ = ipc_roundtrip(&mut stdin, &mut stdout, 9999, &json!({ "op": "shutdown" }));
        let _ = child.wait();
        us
    };
    let pool_wasm = [ass_tags_wasm.clone(), glossary_wasm.clone(), probes_wasm.clone()];
    let pool_cwasm = [ass_tags_cwasm.clone(), glossary_cwasm.clone(), probes_cwasm.clone()];
    let mut per_plugin_matrix = Vec::new();
    let mut shared_matrix = Vec::new();
    for n in [1usize, 5, 7, 15] {
        let ws: Vec<PathBuf> = (0..n).map(|i| pool_wasm[i % pool_wasm.len()].clone()).collect();
        let cs: Vec<PathBuf> = (0..n).map(|i| pool_cwasm[i % pool_cwasm.len()].clone()).collect();
        per_plugin_matrix.push(spawn_and_measure_per_plugin(&exe, &ws, &cs)?);
        shared_matrix.push(spawn_and_measure_shared(&exe, &ws, &cs)?);
    }

    let self_mem = read_proc_memory_kb();
    let report = json!({
        "compile_cold_ms": {
            "probes": probes_cold_ms,
            "ass_tags": ass_tags_cold_ms,
            "glossary": glossary_cold_ms,
        },
        "load_cwasm_ms": {
            "probes": probes_cached_ms,
            "ass_tags": ass_tags_cached_ms,
            "glossary": glossary_cached_ms,
        },
        "latency_us": {
            "ping": ping_us,
            "ipc_ping": ipc_ping_us,
            "api_ping": api_ping_us,
            "widget_2000": widget_2000_us,
            "ass_tags_complete": ass_complete_us,
            "ass_tags_hover": ass_hover_us,
            "stop_trap": stop_latency_us,
        },
        "glossary_5k_lines_ms": glossary_5k_ms,
        "glossary_5k_problems": glossary_5k_problems,
        "isolation": {
            "wasi_probe": serde_json::from_str::<Value>(&wasi_probe).unwrap_or(Value::String(wasi_probe)),
            "oom_trapped": oom_trapped,
            "oom_peak_mb": oom_peak_mb,
            "oom_error": oom_res.err().map(|e| e.to_string()),
            "stop_trapped": stop_trapped,
        },
        "widget_limits": widget_checks,
        "memory_matrix": {
            "per_plugin": per_plugin_matrix,
            "shared_host": shared_matrix,
        },
        "bench_driver_mem_kb": {
            "pss": self_mem.pss_kb,
            "rss": self_mem.rss_kb,
            "vm_hwm": self_mem.vm_hwm_kb,
        },
    });
    println!(
        "{}",
        serde_json::to_string_pretty(&report).map_err(|e| e.to_string())?
    );
    Ok(())
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    if args.iter().any(|a| a == "--serve") {
        if let Err(e) = ipc::serve_stdio() {
            eprintln!("hikari-plugin-host serve error: {e}");
            std::process::exit(1);
        }
        return;
    }
    if let Some(pos) = args.iter().position(|a| a == "--bench") {
        let wasm_dir = args
            .get(pos + 1)
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("."));
        let cache_dir = args
            .get(pos + 2)
            .map(PathBuf::from)
            .unwrap_or_else(|| PathBuf::from("../../out/tmp/cwasm-cache"));
        if let Err(e) = run_bench(&wasm_dir, &cache_dir) {
            eprintln!("hikari-plugin-host bench error: {e}");
            std::process::exit(1);
        }
        return;
    }
    eprintln!("usage: hikari-plugin-host --serve | --bench <wasm-dir> [cache-dir]");
    std::process::exit(2);
}
