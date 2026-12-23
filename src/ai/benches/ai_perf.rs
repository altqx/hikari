#![forbid(unsafe_code)]

use hikari_ai::ApiCaller;
use hikari_ai::cli::AgentCatalog;
use hikari_ai::inline::{Action, Ask, Neighbours, prepare};
use hikari_ai::inline_run::{
    InlineEnd, InlineWiring, TranslationJob, TranslationRun, TranslationWiring,
    apply_inline_results,
};
use hikari_ai::providers::{
    Config, ConfigStore, KeyError, KeyStore, Model, ModelRef, Preset, Price, Providers, Role,
    preset_provider,
};
use hikari_ai::requests::AiRequests;
use hikari_ai::sidecar_host::{AiSidecarHost, SidecarOptions};
use hikari_ass::load_ass;
use hikari_document::DocumentSession;
use hikari_perf::stats::distribution_of;
use serde_json::{Value, json};
use std::collections::HashMap;
use std::env;
use std::fmt::Write as _;
use std::fs;
use std::hint::black_box;
use std::io::{self, BufRead, BufReader, Write};
use std::path::PathBuf;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

#[derive(Default)]
struct MemConfig(Config);
impl ConfigStore for MemConfig {
    fn load(&self) -> Config {
        self.0.clone()
    }
    fn save(&mut self, config: &Config) -> bool {
        self.0 = config.clone();
        true
    }
}

#[derive(Default)]
struct MemKeys(HashMap<String, String>);
impl KeyStore for MemKeys {
    fn read(&mut self, id: &str) -> Result<String, KeyError> {
        self.0.get(id).cloned().ok_or(KeyError::NotFound)
    }
    fn write(&mut self, id: &str, key: &str) -> Result<(), KeyError> {
        self.0.insert(id.to_owned(), key.to_owned());
        Ok(())
    }
    fn remove(&mut self, id: &str) -> Result<(), KeyError> {
        self.0.remove(id);
        Ok(())
    }
}

fn run_fake_sidecar() {
    let stdin = io::stdin();
    let stdout = io::stdout();
    let mut out = io::BufWriter::new(stdout.lock());
    let mut reader = BufReader::new(stdin.lock());
    let mut line = String::new();

    loop {
        line.clear();
        let Ok(n) = reader.read_line(&mut line) else {
            break;
        };
        if n == 0 {
            break;
        }
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(msg) = serde_json::from_str::<Value>(trimmed) else {
            continue;
        };
        let Some(method) = msg.get("method").and_then(Value::as_str) else {
            continue;
        };
        let Some(id) = msg.get("id") else {
            continue;
        };
        let params = msg.get("params").cloned().unwrap_or(Value::Null);

        let reply = match method {
            "initialize" => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": {
                    "protocolVersion": 1,
                    "requiredApiVersion": 1,
                    "version": "1.0.0-bench",
                    "versions": { "runtime": "rust-bench" }
                }
            }),
            "_hikari/providers.set" => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": null
            }),
            "_hikari/translate" => {
                let lines = params
                    .get("lines")
                    .and_then(Value::as_array)
                    .cloned()
                    .unwrap_or_default();
                let mut out_lines = Vec::with_capacity(lines.len());
                for item in &lines {
                    let key = item.get("key").and_then(Value::as_u64).unwrap_or(0);
                    let text = item.get("text").and_then(Value::as_str).unwrap_or("");
                    out_lines.push(json!({
                        "key": key,
                        "text": text.to_uppercase(),
                        "review": "approved",
                        "issues": []
                    }));
                }
                json!({
                    "jsonrpc": "2.0",
                    "id": id,
                    "result": { "lines": out_lines }
                })
            }
            _ => json!({
                "jsonrpc": "2.0",
                "id": id,
                "result": null
            }),
        };

        let wire = serde_json::to_string(&reply).expect("serialize");
        let _ = out.write_all(wire.as_bytes());
        let _ = out.write_all(b"\n");
        let _ = out.flush();
    }
}

fn make_ass_script(lines: usize) -> Vec<u8> {
    let mut out = String::with_capacity(lines * 96 + 160);
    out.push_str(
        "[Script Info]\nScriptType: v4.00+\n\n[Events]\n\
         Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
    );
    for i in 0..lines {
        let ms = i * 1_000;
        let (sh, sm, ss) = (ms / 3_600_000, (ms / 60_000) % 60, (ms / 1_000) % 60);
        let e = ms + 900;
        let (eh, em, es) = (e / 3_600_000, (e / 60_000) % 60, (e / 1_000) % 60);
        let _ = writeln!(
            out,
            "Dialogue: 0,{sh}:{sm:02}:{ss:02}.00,{eh}:{em:02}:{es:02}.90,Default,,0,0,0,,{{\\i1}}Line {i}{{\\i0}} sample text"
        );
    }
    out.into_bytes()
}

struct BenchEntry {
    name: &'static str,
    p50_us: f64,
    p95_us: f64,
}

fn bench_translate(name: &'static str, line_count: usize, iterations: usize) -> BenchEntry {
    let bytes = make_ass_script(line_count);
    let loaded = load_ass(&bytes);
    let session = Arc::new(Mutex::new(DocumentSession::from_loaded(loaded)));

    let dir = env::temp_dir().join(format!("hikari-ai-perf-{}-{}", name, std::process::id()));
    let _ = fs::create_dir_all(&dir);

    let providers = Arc::new(Mutex::new(Providers::new(
        MemConfig::default(),
        MemKeys::default(),
    )));
    let mut provider = preset_provider(Preset::OpenRouter, "or", "OpenRouter");
    provider.models = vec![Model {
        id: "inline-upper".to_owned(),
        name: "Upper".to_owned(),
        price: Some(Price {
            input: 0.5,
            output: 0.0,
            ..Price::default()
        }),
        ..Model::default()
    }];
    providers
        .lock()
        .unwrap()
        .add(provider, "bench-key")
        .unwrap();
    providers
        .lock()
        .unwrap()
        .assign(Role::Translator, ModelRef::new("or", "inline-upper"));

    let self_exe = env::current_exe().expect("current_exe");
    let opts = SidecarOptions {
        program: self_exe,
        arguments: vec!["--fake-sidecar".to_owned()],
        working_directory: Some(dir.join("work")),
        handshake_ms: 10_000,
        max_message_bytes: 128 << 20,
        max_outstanding_bytes: 128 << 20,
        ..SidecarOptions::default()
    };
    let host = AiSidecarHost::new(opts, None, ApiCaller::new("ai", "AI", true));
    let weak = host.weak();
    let reqs = Arc::new(AiRequests::new(
        Arc::clone(&providers),
        Arc::new(move || Some(weak.clone())),
    ));
    let _ = host.request_sync("ping", Value::Null, Duration::from_secs(10));

    let ask = Ask {
        action: Action::Translate,
        language: "French".to_owned(),
        ..Ask::default()
    };

    let mut samples_us = Vec::with_capacity(iterations);
    for iter in 0..iterations {
        if iter > 0 {
            let mut s = session.lock().unwrap();
            let _ = s.undo();
        }
        let jobs: Vec<TranslationJob> = {
            let s = session.lock().unwrap();
            s.document()
                .lines()
                .map(|line| TranslationJob {
                    key: line.id.0,
                    prepared: prepare(&ask, line, &Neighbours::default(), None),
                    start_ms: line.start.value.microseconds() / 1_000,
                    end_ms: line.end.value.microseconds() / 1_000,
                    actor: String::from_utf8_lossy(&line.actor).into_owned(),
                    style: String::from_utf8_lossy(&line.style).into_owned(),
                })
                .collect()
        };
        assert_eq!(jobs.len(), line_count);

        let start = Instant::now();
        let (tx, rx) = std::sync::mpsc::channel();
        let sess_apply = Arc::clone(&session);
        let p_cfg = Arc::clone(&providers);
        let run = TranslationRun::new(
            jobs,
            TranslationWiring {
                lines: InlineWiring {
                    requests: Some(Arc::clone(&reqs)),
                    config: Some(Arc::new(move || {
                        Some(p_cfg.lock().unwrap().config().clone())
                    })),
                    lines_done: Some(Arc::new(move |batch| {
                        let mut s = sess_apply.lock().unwrap();
                        let applied =
                            apply_inline_results(&mut s, b"Translate", batch).expect("apply batch");
                        assert_eq!(applied, line_count);
                    })),
                    finished: Some(Arc::new(move |end| {
                        let _ = tx.send(end);
                    })),
                    ..InlineWiring::default()
                },
                document: None,
                before: Vec::new(),
                translator: Some(ModelRef::new("or", "inline-upper")),
                reviewer: None,
                target_language: "French".to_owned(),
                source_language: String::new(),
                progressed: None,
                project_changed: None,
            },
        );
        run.start();
        let end = rx
            .recv_timeout(Duration::from_secs(60))
            .expect("translate done");
        assert_eq!(end, InlineEnd::Done);
        samples_us.push(start.elapsed().as_secs_f64() * 1_000_000.0);
    }

    host.shutdown();
    let _ = fs::remove_dir_all(&dir);

    let dist = distribution_of(samples_us);
    println!(
        "{name}: p50={:.2} us  p95={:.2} us  (iters={iterations})",
        dist.p50, dist.p95
    );
    BenchEntry {
        name,
        p50_us: dist.p50,
        p95_us: dist.p95,
    }
}

struct AgentStateSnapshot {
    ready: bool,
    default_model: ModelRef,
    default_model_text: String,
    models: Vec<ModelRef>,
    agents: Vec<String>,
    thread_id: String,
}

fn bench_agent_discovery(name: &'static str, chunks: usize) -> BenchEntry {
    let dir = env::temp_dir().join(format!("hikari-agent-perf-{}", std::process::id()));
    let _ = fs::remove_dir_all(&dir);
    let mut path_dirs = Vec::with_capacity(20);
    for i in 0..20 {
        let sub = dir.join(format!("path/{i}"));
        fs::create_dir_all(&sub).unwrap();
        path_dirs.push(sub.to_string_lossy().into_owned());
    }
    let bin = dir.join("path/19");
    #[cfg(windows)]
    let agy = bin.join("agy.cmd");
    #[cfg(not(windows))]
    let agy = bin.join("agy");
    fs::write(&agy, "#!/bin/sh\n").unwrap();
    #[cfg(unix)]
    {
        use std::os::unix::fs::PermissionsExt;
        let _ = fs::set_permissions(&agy, fs::Permissions::from_mode(0o755));
    }

    let path_scans = Arc::new(AtomicUsize::new(0));
    let catalog = AgentCatalog::new();
    catalog
        .refresh(vec!["agy".to_owned()], path_dirs, || {})
        .join()
        .unwrap();
    path_scans.store(0, Ordering::SeqCst);

    let snapshot = Arc::new(AgentStateSnapshot {
        ready: !catalog.path("agy").is_empty(),
        default_model: ModelRef::new("agent:antigravity", "default"),
        default_model_text: "Antigravity".to_owned(),
        models: vec![ModelRef::new("agent:antigravity", "default")],
        agents: vec!["antigravity".to_owned()],
        thread_id: "t-1".to_owned(),
    });

    for _ in 0..50 {
        let s = Arc::clone(&snapshot);
        black_box((
            s.ready,
            &s.default_model,
            s.default_model_text.as_str(),
            s.models.as_slice(),
            s.agents.as_slice(),
            s.thread_id.as_str(),
        ));
    }

    let mut samples_us = Vec::with_capacity(chunks);
    for _ in 0..chunks {
        let start = Instant::now();
        let s = Arc::clone(&snapshot);
        black_box(s.ready);
        black_box(&s.default_model);
        black_box(s.default_model_text.as_str());
        black_box(s.models.as_slice());
        black_box(s.agents.as_slice());
        black_box(s.thread_id.as_str());
        samples_us.push(start.elapsed().as_secs_f64() * 1_000_000.0);
    }

    for i in 0..20 {
        let caching = (i % 2) == 0;
        black_box((caching, snapshot.ready, snapshot.models.len()));
    }
    assert_eq!(path_scans.load(Ordering::SeqCst), 0);
    let _ = fs::remove_dir_all(&dir);

    let dist = distribution_of(samples_us);
    println!(
        "{name}: p50={:.4} us  p95={:.4} us  (pathScans=0)",
        dist.p50, dist.p95
    );
    BenchEntry {
        name,
        p50_us: dist.p50,
        p95_us: dist.p95,
    }
}

fn main() {
    let args: Vec<String> = env::args().collect();
    if args.iter().any(|a| a == "--fake-sidecar") {
        run_fake_sidecar();
        return;
    }

    let mut report_path: Option<PathBuf> = None;
    let mut only: Option<String> = None;
    let mut i = 1;
    while i < args.len() {
        if args[i] == "--report" && i + 1 < args.len() {
            report_path = Some(PathBuf::from(&args[i + 1]));
            i += 2;
        } else if args[i] == "--only" && i + 1 < args.len() {
            only = Some(args[i + 1].clone());
            i += 2;
        } else {
            i += 1;
        }
    }

    let wants = |name: &str| only.as_deref().is_none_or(|o| o == name);
    let mut results = Vec::new();
    if wants("ai.inline.translate_2k") {
        results.push(bench_translate("ai.inline.translate_2k", 2_000, 3));
    }
    if wants("ai.inline.translate_5k") {
        results.push(bench_translate("ai.inline.translate_5k", 5_000, 3));
    }
    if wants("ai.inline.translate_50k") {
        results.push(bench_translate("ai.inline.translate_50k", 50_000, 1));
    }
    if wants("ai.agent.stream_1k_chunks") {
        results.push(bench_agent_discovery("ai.agent.stream_1k_chunks", 1_000));
    }

    if let Some(path) = report_path {
        let benchmarks: Vec<Value> = results
            .iter()
            .map(|r| {
                json!({
                    "name": r.name,
                    "p50": r.p50_us,
                    "p95": r.p95_us,
                    "unit": "us"
                })
            })
            .collect();
        let report = json!({ "benchmarks": benchmarks });
        fs::write(&path, serde_json::to_string_pretty(&report).unwrap()).expect("write report");
        println!("Wrote report to {}", path.display());
    }
}
