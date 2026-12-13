use hikari_ass::load_ass;
use hikari_automation::{
    AutomationPathContext, DialogReply, LuaScriptHost, RunOutcome, ScriptHostEvent,
    ScriptHostState, decode_automation_path, snapshot_for_macro,
};
use hikari_document::{DocumentSession, Selection};
use hikari_lua_protocol::{
    DialogRequest, HostService, HostServiceReply, MacroSnapshot, initial_dialog_result,
};
use hikari_perf::bench::{BenchUnit, BenchmarkResult, RunSummary, wants_workload, write_report};
use hikari_perf::host;
use hikari_perf::stats::distribution_of;
use hikari_subtitle::{Document, LineId};
use std::collections::{BTreeMap, BTreeSet};
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::time::{Duration, Instant};

fn repo_root() -> PathBuf {
    PathBuf::from(env!("CARGO_MANIFEST_DIR"))
        .parent()
        .expect("src")
        .parent()
        .expect("repo root")
        .to_path_buf()
}

fn include_dir() -> String {
    repo_root()
        .join("Automation/automation/Include")
        .to_string_lossy()
        .into_owned()
}

fn autoload_dir() -> PathBuf {
    repo_root().join("Automation/automation/Autoload")
}

fn find_helper_binary() -> PathBuf {
    if let Ok(path) = std::env::var("HIKARI_LUA_HELPER") {
        return PathBuf::from(path);
    }
    let exe = std::env::current_exe().expect("current_exe");
    let exe_name = if cfg!(windows) {
        "hikari-lua-helper.exe"
    } else {
        "hikari-lua-helper"
    };
    if let Some(parent) = exe.parent() {
        let sibling = parent.join(exe_name);
        if sibling.exists() {
            return sibling;
        }
        if let Some(grandparent) = parent.parent() {
            let up = grandparent.join(exe_name);
            if up.exists() {
                return up;
            }
        }
    }
    panic!(
        "hikari-lua-helper binary not found; build `--bin hikari-lua-helper --features vcpkg` or set HIKARI_LUA_HELPER"
    );
}

fn make_result(
    name: &str,
    samples: Vec<f64>,
    observations: BTreeMap<String, f64>,
) -> BenchmarkResult {
    let dist = distribution_of(samples);
    let summary = RunSummary::from(dist);
    BenchmarkResult {
        name: name.to_owned(),
        unit: BenchUnit::Us,
        p50: dist.p50,
        p95: dist.p95,
        max: dist.max,
        p95_spread_percent: 0.0,
        runs: vec![summary],
        observations,
    }
}

fn find_macro(host: &LuaScriptHost, name: &str) -> i32 {
    host.info()
        .macros
        .iter()
        .position(|m| m.name == name)
        .unwrap_or_else(|| panic!("no macro named {name:?}")) as i32
}

fn generate_skew_ass(line_count: usize, selected_index: usize) -> String {
    let mut s = String::with_capacity(line_count * 72 + 512);
    s.push_str(
        "[Script Info]\nScriptType: v4.00+\nPlayResX: 1920\nPlayResY: 1080\n\n\
         [V4+ Styles]\n\
         Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, \
         Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, \
         Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n\
         Style: Default,Arial,48,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,\
         2,10,10,10,1\n\n\
         [Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
    );
    for i in 0..line_count {
        if i == selected_index {
            s.push_str(
                "Dialogue: 0,0:00:00.00,0:00:05.00,Default,,0,0,0,,{\\clip(m 854 284 l 860 284 1168 447 1160 \
                 447)\\1c&H130EE2&}Skew {\\1c&H20FFFF&}gradient {\\1c&HDAFDFF&}test\n",
            );
        } else {
            s.push_str("Dialogue: 0,0:00:00.00,0:00:05.00,Default,,0,0,0,,Plain line\n");
        }
    }
    s
}

fn generate_assf_ass(line_count: usize, with_tags: bool) -> String {
    let mut s = String::from(
        "[Script Info]\nScriptType: v4.00+\nPlayResX: 1920\nPlayResY: 1080\n\n\
         [V4+ Styles]\n\
         Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, \
         Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, \
         Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n\
         Style: Default,Arial,48,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,\
         2,10,10,10,1\n\n\
         [Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
    );
    let row = if with_tags {
        "Dialogue: 0,0:00:00.00,0:00:05.00,Default,,0,0,0,,{\\an5\\pos(960,540)\\fnArial\\fs48\\fscx105\\fscy95\
         \\fsp1.5\\frz-12.5\\frx3\\fry-2\\fax0.1\\bord2.5\\shad1.5\\blur1.2\\1c&H112233&\\3c&H445566&\\alpha&H10&\
         \\fad(100,150)\\clip(10,20,300,400)\\t(0,250,\\fs52)}Sign text\n"
    } else {
        "Dialogue: 0,0:00:00.00,0:00:05.00,Default,,0,0,0,,Plain dialogue text without override tags\n"
    };
    s.reserve(line_count * row.len());
    for _ in 0..line_count {
        s.push_str(row);
    }
    s
}

fn bench_task_flood(helper: &Path, work_dir: &Path) -> BenchmarkResult {
    let script_path = work_dir.join("task-flood.lua");
    std::fs::write(
        &script_path,
        "script_name = 'Task flood'\n\
         aegisub.register_macro('Flood', '', function()\n\
           for i = 1, 20000 do aegisub.progress.task('Making gradient, line (' .. i .. ' / 20000)') end\n\
         end)\n",
    )
    .unwrap();
    let host = LuaScriptHost::new(
        helper,
        script_path.to_string_lossy().into_owned(),
        include_dir(),
        3,
    );
    let tasks = Arc::new(AtomicUsize::new(0));
    let tasks_cb = Arc::clone(&tasks);
    host.set_listener(Arc::new(move |ev| {
        if matches!(ev, ScriptHostEvent::Task(_)) {
            tasks_cb.fetch_add(1, Ordering::Relaxed);
        }
    }));
    host.load();
    assert_eq!(
        host.wait_loaded(Duration::from_secs(30)),
        ScriptHostState::Ready,
        "{}",
        host.last_error()
    );
    let idx = find_macro(&host, "Flood");
    let empty = MacroSnapshot::default();
    let run_once = || -> f64 {
        tasks.store(0, Ordering::Relaxed);
        let t0 = Instant::now();
        assert!(host.run(idx, &empty, false));
        let (outcome, msg) = host.wait_finished(Duration::from_secs(60)).expect("finish");
        let us = t0.elapsed().as_secs_f64() * 1e6;
        assert_eq!(outcome, RunOutcome::Ok, "{msg}");
        us
    };
    let _ = run_once();
    let mut samples = Vec::with_capacity(5);
    let mut last_tasks = 0;
    for _ in 0..5 {
        samples.push(run_once());
        last_tasks = tasks.load(Ordering::Relaxed);
    }
    make_result(
        "lualib.progress_task_flood_20k",
        samples,
        BTreeMap::from([("task_events".to_owned(), last_tasks as f64)]),
    )
}

fn bench_skew_gradient(helper: &Path, work_dir: &Path) -> BenchmarkResult {
    let lines = 20_000usize;
    let selected = 10_000usize;
    let ass = generate_skew_ass(lines, selected);
    let mut session = DocumentSession::new(Document::new(load_ass(ass.as_bytes()).document), false);
    let sel_id = session.document().lines().nth(selected).unwrap().id;
    session.set_selection(Selection {
        active: Some(sel_id),
        anchor: Some(sel_id),
        extent: Some(sel_id),
        selected: BTreeSet::from([sel_id]),
    });
    let snapshot = snapshot_for_macro(&mut session).expect("snapshot");

    let user_dir = work_dir.to_string_lossy().into_owned();
    let host = LuaScriptHost::new(
        helper,
        autoload_dir()
            .join("skew gradient.lua")
            .to_string_lossy()
            .into_owned(),
        include_dir(),
        3,
    );
    host.set_service_handler(Some(Arc::new(move |r, reply| match r.service {
        HostService::DecodePath => {
            let mut out = HostServiceReply::ok();
            out.strings = vec![user_dir.clone()];
            reply(out);
        }
        HostService::TextExtents => {
            let mut out = HostServiceReply::ok();
            out.numbers = vec![r.strings[0].len() as f64 * 24.0, 48.0, 10.0, 0.0];
            reply(out);
        }
        _ => reply(HostServiceReply::unavailable()),
    })));
    host.set_dialog_handler(Some(Arc::new(|req: DialogRequest, reply: DialogReply| {
        let mut res = initial_dialog_result(&req);
        res.pressed = 0;
        reply(res);
    })));
    let tasks = Arc::new(AtomicUsize::new(0));
    let tasks_cb = Arc::clone(&tasks);
    host.set_listener(Arc::new(move |ev| {
        if matches!(ev, ScriptHostEvent::Task(_)) {
            tasks_cb.fetch_add(1, Ordering::Relaxed);
        }
    }));
    host.load();
    assert_eq!(
        host.wait_loaded(Duration::from_secs(30)),
        ScriptHostState::Ready,
        "{}",
        host.last_error()
    );
    let idx = find_macro(&host, "Skew gradient");
    let run_once = || -> (f64, usize) {
        tasks.store(0, Ordering::Relaxed);
        let t0 = Instant::now();
        assert!(host.run(idx, &snapshot, false));
        let (outcome, msg) = host
            .wait_finished(Duration::from_secs(120))
            .expect("finish");
        let us = t0.elapsed().as_secs_f64() * 1e6;
        assert_eq!(outcome, RunOutcome::Ok, "{msg}");
        let out_lines = host.last_result().expect("res").dialogues.len();
        (us, out_lines)
    };
    let _ = run_once();
    let mut samples = Vec::with_capacity(5);
    let mut last_tasks = 0;
    let mut output_lines = 0;
    for _ in 0..5 {
        let (us, n) = run_once();
        samples.push(us);
        last_tasks = tasks.load(Ordering::Relaxed);
        output_lines = n;
    }
    make_result(
        "lualib.skew_gradient_20k",
        samples,
        BTreeMap::from([
            ("task_events".to_owned(), last_tasks as f64),
            ("output_lines".to_owned(), output_lines as f64),
        ]),
    )
}

fn bench_assf_parse(helper: &Path, work_dir: &Path, with_tags: bool) -> BenchmarkResult {
    let lines = 5_000usize;
    let automation = work_dir.join("Automation");
    for sub in ["config", "log", "autosave", "temp"] {
        std::fs::create_dir_all(automation.join(sub)).unwrap();
    }
    std::fs::write(
        automation.join("config/l0.DependencyControl.json"),
        r#"{"config": {"updaterEnabled": false}}"#,
    )
    .unwrap();
    let script_path = work_dir.join("assf-parse.lua");
    std::fs::write(
        &script_path,
        "script_name = 'ASSF parse bench'\n\
         local LineCollection = require('a-mo.LineCollection')\n\
         local ASS = require('l0.ASSFoundation')\n\
         aegisub.register_macro('Parse', '', function(subs, sel)\n\
           local parsed = 0\n\
           LineCollection(subs, sel):runCallback(function(_, line)\n\
             ASS:parse(line)\n\
             parsed = parsed + 1\n\
           end)\n\
           aegisub.log('%d', parsed)\n\
         end)\n",
    )
    .unwrap();

    let ass = generate_assf_ass(lines, with_tags);
    let mut session = DocumentSession::new(Document::new(load_ass(ass.as_bytes()).document), false);
    let all: BTreeSet<LineId> = session.document().lines().map(|l| l.id).collect();
    let first = *all.iter().next().unwrap();
    session.set_selection(Selection {
        active: Some(first),
        anchor: Some(first),
        extent: all.iter().last().copied(),
        selected: all,
    });
    let snapshot = snapshot_for_macro(&mut session).expect("snapshot");

    let paths = AutomationPathContext {
        automation_dir: automation.to_string_lossy().into_owned(),
        windows: cfg!(windows),
        ..AutomationPathContext::default()
    };
    let host = LuaScriptHost::new(
        helper,
        script_path.to_string_lossy().into_owned(),
        include_dir(),
        3,
    );
    host.set_service_handler(Some(Arc::new(move |r, reply| {
        if r.service != HostService::DecodePath {
            reply(HostServiceReply::unavailable());
            return;
        }
        let mut out = HostServiceReply::ok();
        out.strings = vec![decode_automation_path(&r.strings[0], &paths)];
        reply(out);
    })));
    host.load();
    assert_eq!(
        host.wait_loaded(Duration::from_secs(30)),
        ScriptHostState::Ready,
        "{}",
        host.last_error()
    );
    let idx = find_macro(&host, "Parse");
    let run_once = || -> f64 {
        let t0 = Instant::now();
        assert!(host.run(idx, &snapshot, false));
        let (outcome, msg) = host
            .wait_finished(Duration::from_secs(120))
            .expect("finish");
        let us = t0.elapsed().as_secs_f64() * 1e6;
        assert_eq!(outcome, RunOutcome::Ok, "{msg}");
        us
    };
    let _ = run_once();
    let samples = (0..5).map(|_| run_once()).collect();
    make_result(
        if with_tags {
            "lualib.assf_parse_5k"
        } else {
            "lualib.assf_parse_plain_5k"
        },
        samples,
        BTreeMap::from([
            ("lines".to_owned(), lines as f64),
            (
                "tags_per_line".to_owned(),
                if with_tags { 20.0 } else { 0.0 },
            ),
        ]),
    )
}

fn bench_assf_effective_tags(helper: &Path, work_dir: &Path) -> BenchmarkResult {
    let lines = 500usize;
    let tag_sections = 20usize;
    let automation = work_dir.join("Automation");
    for sub in ["config", "log", "autosave", "temp"] {
        std::fs::create_dir_all(automation.join(sub)).unwrap();
    }
    std::fs::write(
        automation.join("config/l0.DependencyControl.json"),
        r#"{"config": {"updaterEnabled": false}}"#,
    )
    .unwrap();
    let script_path = work_dir.join("assf-eff-tags-bench.lua");
    std::fs::write(
        &script_path,
        "script_name = 'ASSF effective tags bench'\n\
         local LineCollection = require('a-mo.LineCollection')\n\
         local ASS = require('l0.ASSFoundation')\n\
         aegisub.register_macro('EffTags', '', function(subs, sel)\n\
           local totalW = 0\n\
           LineCollection(subs, sel):runCallback(function(_, line)\n\
             local data = ASS:parse(line)\n\
             local w = data:getTextExtents()\n\
             data:getDefaultTags()\n\
             totalW = totalW + w\n\
           end)\n\
           aegisub.log('%g', totalW)\n\
         end)\n",
    )
    .unwrap();

    let mut row = String::from("Dialogue: 0,0:00:00.00,0:00:05.00,Default,,0,0,0,,");
    for s in 0..tag_sections {
        row.push_str(&format!("{{\\fs{}\\bord{}}}t{s}", 24 + s, 1 + (s % 4)));
    }
    row.push('\n');
    let mut ass = String::from(
        "[Script Info]\nScriptType: v4.00+\nPlayResX: 1920\nPlayResY: 1080\n\n\
         [V4+ Styles]\n\
         Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, \
         Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, \
         Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n\
         Style: Default,Arial,48,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,\
         2,10,10,10,1\n\n\
         [Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
    );
    for _ in 0..lines {
        ass.push_str(&row);
    }
    let mut session = DocumentSession::new(Document::new(load_ass(ass.as_bytes()).document), false);
    let all: BTreeSet<LineId> = session.document().lines().map(|l| l.id).collect();
    let first = *all.iter().next().unwrap();
    session.set_selection(Selection {
        active: Some(first),
        anchor: Some(first),
        extent: all.iter().last().copied(),
        selected: all,
    });
    let snapshot = snapshot_for_macro(&mut session).expect("snapshot");

    let paths = AutomationPathContext {
        automation_dir: automation.to_string_lossy().into_owned(),
        windows: cfg!(windows),
        ..AutomationPathContext::default()
    };
    let host = LuaScriptHost::new(
        helper,
        script_path.to_string_lossy().into_owned(),
        include_dir(),
        3,
    );
    host.set_service_handler(Some(Arc::new(move |r, reply| match r.service {
        HostService::DecodePath => {
            let mut out = HostServiceReply::ok();
            out.strings = vec![decode_automation_path(&r.strings[0], &paths)];
            reply(out);
        }
        HostService::TextExtents => {
            let mut out = HostServiceReply::ok();
            out.numbers = vec![r.strings[0].len() as f64 * 20.0, 48.0, 10.0, 0.0];
            reply(out);
        }
        _ => reply(HostServiceReply::unavailable()),
    })));
    host.load();
    assert_eq!(
        host.wait_loaded(Duration::from_secs(30)),
        ScriptHostState::Ready,
        "{}",
        host.last_error()
    );
    let idx = find_macro(&host, "EffTags");
    let run_once = || -> f64 {
        let t0 = Instant::now();
        assert!(host.run(idx, &snapshot, false));
        let (outcome, msg) = host
            .wait_finished(Duration::from_secs(120))
            .expect("finish");
        let us = t0.elapsed().as_secs_f64() * 1e6;
        assert_eq!(outcome, RunOutcome::Ok, "{msg}");
        us
    };
    let _ = run_once();
    let samples = (0..5).map(|_| run_once()).collect();
    make_result(
        "lualib.assf_effective_tags",
        samples,
        BTreeMap::from([
            ("lines".to_owned(), lines as f64),
            ("tag_sections".to_owned(), tag_sections as f64),
        ]),
    )
}

fn bench_re_sub_50k(helper: &Path, work_dir: &Path) -> BenchmarkResult {
    let calls = 50_000usize;
    let script_path = work_dir.join("re-sub-50k.lua");
    std::fs::write(
        &script_path,
        "script_name = 're.sub 50k bench'\n\
         local re = require('aegisub.re')\n\
         aegisub.register_macro('ReSub', '', function()\n\
           local line = '{\\\\an5\\\\fs48\\\\bord2}Sample subtitle line text'\n\
           local changed = 0\n\
           for i = 1, 50000 do\n\
             local out = re.sub(line, '\\\\\\\\fs\\\\d+', '')\n\
             if #out < #line then changed = changed + 1 end\n\
           end\n\
           aegisub.log('%d', changed)\n\
         end)\n",
    )
    .unwrap();
    let host = LuaScriptHost::new(
        helper,
        script_path.to_string_lossy().into_owned(),
        include_dir(),
        3,
    );
    host.load();
    assert_eq!(
        host.wait_loaded(Duration::from_secs(30)),
        ScriptHostState::Ready,
        "{}",
        host.last_error()
    );
    let idx = find_macro(&host, "ReSub");
    let empty = MacroSnapshot::default();
    let run_once = || -> f64 {
        let t0 = Instant::now();
        assert!(host.run(idx, &empty, false));
        let (outcome, msg) = host
            .wait_finished(Duration::from_secs(120))
            .expect("finish");
        let us = t0.elapsed().as_secs_f64() * 1e6;
        assert_eq!(outcome, RunOutcome::Ok, "{msg}");
        us
    };
    let _ = run_once();
    let samples = (0..5).map(|_| run_once()).collect();
    make_result(
        "lualib.re_sub_50k",
        samples,
        BTreeMap::from([("calls".to_owned(), calls as f64)]),
    )
}

fn bench_bezier_60char(helper: &Path) -> BenchmarkResult {
    let ass = "\
[Script Info]
ScriptType: v4.00+
PlayResX: 1920
PlayResY: 1080

[V4+ Styles]
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding
Style: Default,Arial,32,&H00FFFFFF,&H000000FF,&H00000000,&H80000000,0,0,0,0,100,100,0,0,1,2,2,2,20,20,20,1

[Events]
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text
Dialogue: 0,0:00:00.00,0:00:05.00,Default,,0,0,0,,{\\clip(m 50 900 b 200 100 1700 100 1850 900)}The quick brown fox jumps over the lazy dog near the river!!
";
    let mut session = DocumentSession::new(Document::new(load_ass(ass.as_bytes()).document), false);
    let id = session.document().lines().next().unwrap().id;
    session.set_selection(Selection {
        active: Some(id),
        anchor: Some(id),
        extent: Some(id),
        selected: BTreeSet::from([id]),
    });
    let snapshot = snapshot_for_macro(&mut session).expect("snapshot");

    let host = LuaScriptHost::new(
        helper,
        autoload_dir()
            .join("BezierToText.lua")
            .to_string_lossy()
            .into_owned(),
        include_dir(),
        3,
    );
    host.set_service_handler(Some(Arc::new(|r, reply| {
        if r.service == HostService::TextExtents {
            let mut out = HostServiceReply::ok();
            out.numbers = vec![r.strings[0].len() as f64 * 17.6, 32.0, 6.72, 0.0];
            reply(out);
        } else {
            reply(HostServiceReply::unavailable());
        }
    })));
    host.load();
    assert_eq!(
        host.wait_loaded(Duration::from_secs(30)),
        ScriptHostState::Ready,
        "{}",
        host.last_error()
    );
    let idx = find_macro(&host, "Bezier");
    let run_once = || -> (f64, usize) {
        let t0 = Instant::now();
        assert!(host.run(idx, &snapshot, false));
        let (outcome, msg) = host.wait_finished(Duration::from_secs(60)).expect("finish");
        let us = t0.elapsed().as_secs_f64() * 1e6;
        assert_eq!(outcome, RunOutcome::Ok, "{msg}");
        let n = host.last_result().expect("res").dialogues.len();
        (us, n)
    };
    let _ = run_once();
    let mut samples = Vec::with_capacity(5);
    let mut output_lines = 0;
    for _ in 0..5 {
        let (us, n) = run_once();
        samples.push(us);
        output_lines = n;
    }
    make_result(
        "lualib.bezier_60char",
        samples,
        BTreeMap::from([("output_lines".to_owned(), output_lines as f64)]),
    )
}

fn main() {
    let args: Vec<String> = std::env::args().collect();
    let mut report_path: Option<PathBuf> = None;
    let mut only: Option<String> = None;
    let mut i = 1;
    while i < args.len() {
        match args[i].as_str() {
            "--only" => {
                i += 1;
                only = args.get(i).cloned();
            }
            "--report" => {
                i += 1;
                report_path = args.get(i).map(PathBuf::from);
            }
            other if report_path.is_none() && !other.starts_with("--") => {
                report_path = Some(PathBuf::from(other));
            }
            _ => {}
        }
        i += 1;
    }

    let helper = find_helper_binary();
    let work_dir = std::env::temp_dir().join(format!("hikari-lualib-perf-{}", std::process::id()));
    let _ = std::fs::remove_dir_all(&work_dir);
    std::fs::create_dir_all(&work_dir).unwrap();

    let mut results = Vec::new();
    type BenchFn = fn(&Path, &Path) -> BenchmarkResult;
    let specs: &[(&str, BenchFn)] = &[
        ("lualib.progress_task_flood_20k", bench_task_flood),
        ("lualib.skew_gradient_20k", bench_skew_gradient),
        ("lualib.assf_parse_5k", |h, d| bench_assf_parse(h, d, true)),
        ("lualib.assf_parse_plain_5k", |h, d| {
            bench_assf_parse(h, d, false)
        }),
        ("lualib.assf_effective_tags", bench_assf_effective_tags),
        ("lualib.re_sub_50k", bench_re_sub_50k),
        ("lualib.bezier_60char", |h, _| bench_bezier_60char(h)),
    ];

    for &(name, func) in specs {
        if !wants_workload(only.as_deref(), name) {
            continue;
        }
        let r = func(&helper, &work_dir);
        println!(
            "{name} p50={:.2} us ({:.2} ms) p95={:.2} us ({:.2} ms)",
            r.p50,
            r.p50 / 1000.0,
            r.p95,
            r.p95 / 1000.0
        );
        results.push(r);
    }

    let _ = std::fs::remove_dir_all(&work_dir);
    if let Some(path) = report_path {
        let host_info = host::current();
        write_report(&path, &host_info, false, results).expect("write report");
    }
}
