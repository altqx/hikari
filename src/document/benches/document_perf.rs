#![forbid(unsafe_code)]

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::fs;
use std::hint::black_box;
use std::path::PathBuf;

use hikari_ass::{Loaded, SaveOptions, encode_ass, load_ass};
use hikari_document::{DocumentSession, DocumentStore, LineId, load_ass_file_sync};
use hikari_perf::bench::{
    BenchSpec, BenchUnit, BenchmarkResult, memory_result, run, run_with_setup, wants_workload,
    write_report,
};
use hikari_perf::host;
use hikari_subtitle::encode_ass_attachment;

const COMMITS_BEFORE_NEW_HISTORY: usize = 50;
const FONT_COMMITS_BEFORE_NEW_HISTORY: usize = 10;
const HISTORY_COMMITS: usize = 100;
const FONT_HISTORY_COMMITS: usize = 20;

fn generate_core_script(lines: usize, tl_mode: bool, font_bytes: usize) -> Vec<u8> {
    let mut s = String::from("[Script Info]\nScriptType: v4.00+\n");
    if tl_mode {
        s.push_str("TLMode: Yes\nTLMode Style: TLMode Original\n");
    }
    s.push_str(
        "\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
    );
    for i in 0..lines {
        let ms = i * 1_000;
        let (sh, sm, ss) = (ms / 3_600_000, ms / 60_000 % 60, ms / 1_000 % 60);
        let end_ms = ms + 900;
        let (eh, em, es) = (
            end_ms / 3_600_000,
            end_ms / 60_000 % 60,
            end_ms / 1_000 % 60,
        );
        if tl_mode {
            s.push_str(&format!(
                "Comment: 0,{sh}:{sm:02}:{ss:02}.00,{eh}:{em:02}:{es:02}.90,TLMode Original,,0,0,0,,Original {i}\n"
            ));
        }
        s.push_str(&format!(
            "Dialogue: 0,{sh}:{sm:02}:{ss:02}.00,{eh}:{em:02}:{es:02}.90,Default,,0,0,0,,{{\\i1}}Line {i}{{\\i0}} with some text\n"
        ));
    }
    if font_bytes > 0 {
        let font: Vec<u8> = (0..font_bytes)
            .map(|i| ((i as u32).wrapping_mul(2_654_435_761) >> 24) as u8)
            .collect();
        s.push_str("\n[Fonts]\nfontname: generated_0.ttf\n");
        for line in encode_ass_attachment(&font) {
            s.push_str(std::str::from_utf8(&line).expect("ASCII uuencode"));
            s.push('\n');
        }
    }
    s.into_bytes()
}

fn resident_mib() -> Option<f64> {
    #[cfg(target_os = "linux")]
    {
        let status = fs::read_to_string("/proc/self/status").ok()?;
        for line in status.lines() {
            if let Some(rest) = line.strip_prefix("VmRSS:") {
                let kb: f64 = rest.split_whitespace().next()?.parse().ok()?;
                return Some(kb / 1024.0);
            }
        }
        None
    }
    #[cfg(not(target_os = "linux"))]
    {
        None
    }
}

fn commit_one(session: &mut DocumentSession, ids: &[LineId], edit_idx: &mut usize) {
    let id = ids[*edit_idx * 7_919 % ids.len()];
    let text = format!("Edit {}", *edit_idx).into_bytes();
    *edit_idx += 1;
    assert!(session.edit_draft_text(id, text));
    assert!(session.commit_draft());
}

fn measure_history(name: &str, base: &Loaded, ids: &[LineId], commits: usize) -> BenchmarkResult {
    let rss_before = resident_mib();
    let mut session = DocumentSession::from_loaded(base.clone());
    let mut edit_idx = 0usize;
    let mut observations = BTreeMap::new();
    let mut final_rss_delta = 0.0_f64;
    let mut final_hist_mib = 0.0_f64;

    for step in 1..=commits {
        commit_one(&mut session, ids, &mut edit_idx);
        if step == 20 || step == 100 || step == commits {
            let rss_delta = match (rss_before, resident_mib()) {
                (Some(before), Some(after)) => (after - before).max(0.0),
                _ => 0.0,
            };
            let hist_mib = session.history_bytes() as f64 / 1_048_576.0;
            observations.insert(format!("residentMiBAfter{step}Commits"), rss_delta);
            observations.insert(format!("historyMiBAfter{step}Commits"), hist_mib);
            if step == commits {
                final_rss_delta = rss_delta;
                final_hist_mib = hist_mib;
            }
        }
    }
    black_box(session.revision());

    let primary_mib = final_rss_delta.max(final_hist_mib);
    println!(
        "{name}@{commits}: primary={primary_mib:.2} MiB  rss_delta={final_rss_delta:.2} MiB  history_bytes={final_hist_mib:.2} MiB"
    );
    memory_result(name, primary_mib, primary_mib, primary_mib, observations)
}

fn print_timed(r: &BenchmarkResult) {
    println!(
        "{}: p50={:.2} {}  p95={:.2} {}  max={:.2} {}  spread={:.1}%",
        r.name,
        r.p50,
        r.unit.as_str(),
        r.p95,
        r.unit.as_str(),
        r.max,
        r.unit.as_str(),
        r.p95_spread_percent
    );
}

fn parse_args() -> (Option<PathBuf>, Option<String>, bool) {
    let mut out = None;
    let mut only = None;
    let mut core_only = false;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--out" => out = args.next().map(PathBuf::from),
            "--only" => only = args.next(),
            "--core" => core_only = true,
            "--bench" => {}
            _ => {}
        }
    }
    (out, only, core_only)
}

fn main() {
    let (out_path, only, core_only) = parse_args();
    let only_ref = only.as_deref();
    let mut results = Vec::new();
    let wants = |name: &str| {
        if core_only && !name.starts_with("core.") {
            return false;
        }
        wants_workload(only_ref, name)
    };

    let needs_plain_script = [
        "core.ass_load.50k_lines",
        "core.ass_save.50k_lines",
        "core.edit_session.commit.50k",
        "core.edit_session.history.50k",
        "undo.step.50k",
        "document.save_sync.50k",
    ]
    .iter()
    .any(|w| wants(w));

    let script = needs_plain_script.then(|| generate_core_script(50_000, false, 0));

    if wants("core.ass_load.50k_lines") {
        let script = script.as_ref().expect("plain script generated");
        let spec = BenchSpec::standard("core.ass_load.50k_lines", BenchUnit::Us);
        let res = run(&spec, || {
            let loaded = load_ass(black_box(script));
            assert_eq!(loaded.document.lines().count(), 50_000);
            drop(black_box(loaded));
        })
        .expect("core.ass_load.50k_lines");
        print_timed(&res);
        results.push(res);
    }

    let needs_plain_loaded = [
        "core.ass_save.50k_lines",
        "core.edit_session.commit.50k",
        "core.edit_session.history.50k",
        "undo.step.50k",
        "document.save_sync.50k",
    ]
    .iter()
    .any(|w| wants(w));
    let loaded = needs_plain_loaded.then(|| load_ass(script.as_ref().expect("plain script")));
    let ids: Vec<LineId> = loaded
        .as_ref()
        .map(|l| l.document.lines().map(|line| line.id).collect())
        .unwrap_or_default();

    if wants("core.ass_save.50k_lines") {
        let script = script.as_ref().expect("plain script");
        let loaded = loaded.as_ref().expect("plain loaded");
        let spec = BenchSpec::standard("core.ass_save.50k_lines", BenchUnit::Us);
        let res = run(&spec, || {
            let out = encode_ass(black_box(&loaded.document), SaveOptions::default());
            assert_eq!(out.len(), script.len());
            drop(black_box(out));
        })
        .expect("core.ass_save.50k_lines");
        print_timed(&res);
        results.push(res);
    }

    if wants("core.ass_save.renderer.tlmode.50k_lines") {
        let tl_script = generate_core_script(50_000, true, 0);
        let tl_loaded = load_ass(&tl_script);
        let spec = BenchSpec::standard("core.ass_save.renderer.tlmode.50k_lines", BenchUnit::Us);
        let res = run(&spec, || {
            let out = encode_ass(
                black_box(&tl_loaded.document),
                SaveOptions {
                    renderer: true,
                    hide_original_on_video: false,
                },
            );
            assert!(!out.is_empty());
            drop(black_box(out));
        })
        .expect("core.ass_save.renderer.tlmode.50k_lines");
        print_timed(&res);
        results.push(res);
    }

    if wants("core.edit_session.commit.50k") {
        let loaded = loaded.as_ref().expect("plain loaded");
        let state = RefCell::new((None::<DocumentSession>, COMMITS_BEFORE_NEW_HISTORY, 0usize));
        let spec = BenchSpec::standard("core.edit_session.commit.50k", BenchUnit::Us);
        let res = run_with_setup(
            &spec,
            || {
                let mut st = state.borrow_mut();
                if st.1 >= COMMITS_BEFORE_NEW_HISTORY {
                    st.0 = Some(DocumentSession::from_loaded(loaded.clone()));
                    st.1 = 0;
                }
            },
            |()| {
                let mut st = state.borrow_mut();
                let (session, since_reset, edit_idx) = &mut *st;
                commit_one(session.as_mut().expect("session"), &ids, edit_idx);
                *since_reset += 1;
            },
        )
        .expect("core.edit_session.commit.50k");
        print_timed(&res);
        results.push(res);
    }

    if wants("core.edit_session.history.50k") {
        let loaded = loaded.as_ref().expect("plain loaded");
        results.push(measure_history(
            "core.edit_session.history.50k",
            loaded,
            &ids,
            HISTORY_COMMITS,
        ));
    }

    let needs_fonts = [
        "core.edit_session.commit.50k_fonts",
        "core.edit_session.history.50k_fonts",
    ]
    .iter()
    .any(|w| wants(w));
    if needs_fonts {
        let font_script = generate_core_script(50_000, false, 5 * 1024 * 1024);
        let font_loaded = load_ass(&font_script);
        let font_ids: Vec<LineId> = font_loaded.document.lines().map(|l| l.id).collect();

        if wants("core.edit_session.commit.50k_fonts") {
            let state = RefCell::new((
                None::<DocumentSession>,
                FONT_COMMITS_BEFORE_NEW_HISTORY,
                0usize,
            ));
            let spec = BenchSpec::standard("core.edit_session.commit.50k_fonts", BenchUnit::Us);
            let res = run_with_setup(
                &spec,
                || {
                    let mut st = state.borrow_mut();
                    if st.1 >= FONT_COMMITS_BEFORE_NEW_HISTORY {
                        st.0 = Some(DocumentSession::from_loaded(font_loaded.clone()));
                        st.1 = 0;
                    }
                },
                |()| {
                    let mut st = state.borrow_mut();
                    let (session, since_reset, edit_idx) = &mut *st;
                    commit_one(session.as_mut().expect("session"), &font_ids, edit_idx);
                    *since_reset += 1;
                },
            )
            .expect("core.edit_session.commit.50k_fonts");
            print_timed(&res);
            results.push(res);
        }

        if wants("core.edit_session.history.50k_fonts") {
            results.push(measure_history(
                "core.edit_session.history.50k_fonts",
                &font_loaded,
                &font_ids,
                FONT_HISTORY_COMMITS,
            ));
        }
    }

    if wants("undo.step.50k") {
        let loaded = loaded.as_ref().expect("plain loaded");
        let mut undo_session = DocumentSession::from_loaded(loaded.clone());
        let mut undo_idx = 0usize;
        for _ in 0..500 {
            commit_one(&mut undo_session, &ids, &mut undo_idx);
        }
        let mut flip = false;
        let spec = BenchSpec::standard("undo.step.50k", BenchUnit::Us);
        let res = run(&spec, || {
            let ok = if !flip {
                undo_session.undo()
            } else {
                undo_session.redo()
            };
            flip = !flip;
            assert!(ok);
            black_box(undo_session.revision());
        })
        .expect("undo.step.50k");
        print_timed(&res);
        results.push(res);
    }

    if wants("document.save_sync.50k") {
        let script = script.as_ref().expect("plain script");
        let scratch = std::env::temp_dir().join(format!("hikari-doc-perf-{}", std::process::id()));
        let _ = fs::create_dir_all(&scratch);
        let path = scratch.join("save50k.ass");
        fs::write(&path, script).expect("write initial bench file");
        let mut store = DocumentStore::new();
        let doc_id = store
            .activate(load_ass_file_sync(&path, None).expect("load bench file"))
            .expect("activate");
        let state = RefCell::new((store, 0usize));
        let spec = BenchSpec::standard("document.save_sync.50k", BenchUnit::Us);
        let res = run_with_setup(
            &spec,
            || {
                let mut st = state.borrow_mut();
                let id = ids[st.1 % ids.len()];
                st.1 += 1;
                let save_idx = st.1;
                let s = st.0.session_mut(doc_id).expect("session");
                assert!(s.edit_draft_text(id, format!("Saved {save_idx}").into_bytes()));
            },
            |()| {
                let mut st = state.borrow_mut();
                let outcome = st.0.save_sync(doc_id, None, None, false).expect("save");
                assert!(outcome.published());
                assert!(!st.0.session(doc_id).expect("session").is_dirty());
            },
        )
        .expect("document.save_sync.50k");
        print_timed(&res);
        results.push(res);
        let _ = fs::remove_dir_all(&scratch);
    }

    if let Some(path) = out_path {
        let current = host::current();
        write_report(&path, &current, true, results).expect("write document_perf report");
    }
}
