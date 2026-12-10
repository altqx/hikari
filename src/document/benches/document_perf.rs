#![forbid(unsafe_code)]

use hikari_ass::{SaveOptions, encode_ass, load_ass};
use hikari_document::{DocumentSession, DocumentStore, LineId, load_ass_file_sync};
use hikari_perf::stats::distribution_of;
use hikari_subtitle::encode_ass_attachment;
use std::fs;
use std::hint::black_box;
use std::time::Instant;

const RUNS: usize = 5;
const SAMPLES: usize = 200;
const WARMUP: usize = 20;
const COMMITS_BEFORE_NEW_HISTORY: usize = 50;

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

fn run_timed<S>(
    name: &str,
    samples_per_run: usize,
    state: &mut S,
    mut before_each: impl FnMut(&mut S),
    mut op: impl FnMut(&mut S),
) -> (f64, f64, f64) {
    let mut run_p50s = Vec::with_capacity(RUNS);
    let mut run_p95s = Vec::with_capacity(RUNS);
    for _ in 0..RUNS {
        for _ in 0..WARMUP.min(samples_per_run) {
            before_each(state);
            op(state);
        }
        let mut samples = Vec::with_capacity(samples_per_run);
        for _ in 0..samples_per_run {
            before_each(state);
            let start = Instant::now();
            op(state);
            samples.push(start.elapsed().as_secs_f64() * 1_000_000.0);
        }
        let dist = distribution_of(samples);
        run_p50s.push(dist.p50);
        run_p95s.push(dist.p95);
    }
    run_p50s.sort_by(f64::total_cmp);
    run_p95s.sort_by(f64::total_cmp);
    let med_p50 = run_p50s[RUNS / 2];
    let med_p95 = run_p95s[RUNS / 2];
    let spread = if run_p95s[0] > 0.0 {
        (run_p95s[RUNS - 1] - run_p95s[0]) / med_p95 * 100.0
    } else {
        0.0
    };
    println!("{name}: p50={med_p50:.2} us  p95={med_p95:.2} us  spread={spread:.1}%");
    (med_p50, med_p95, spread)
}

fn commit_one(session: &mut DocumentSession, ids: &[LineId], edit_idx: &mut usize) {
    let id = ids[*edit_idx * 7_919 % ids.len()];
    let text = format!("Edit {}", *edit_idx).into_bytes();
    *edit_idx += 1;
    assert!(session.edit_draft_text(id, text));
    assert!(session.commit_draft());
}

fn measure_history(name: &str, base: &hikari_ass::Loaded, ids: &[LineId], commits: usize) {
    let rss_before = resident_mib();
    let mut session = DocumentSession::from_loaded(base.clone());
    let mut edit_idx = 0usize;
    for step in 1..=commits {
        commit_one(&mut session, ids, &mut edit_idx);
        if step == 20 || step == 100 || step == commits {
            let rss_delta = match (rss_before, resident_mib()) {
                (Some(b), Some(a)) => format!("{:.2} MiB", (a - b).max(0.0)),
                _ => String::from("n/a"),
            };
            let hist_mib = session.history_bytes() as f64 / 1_048_576.0;
            println!("{name}@{step}: rss_delta={rss_delta}  history_bytes={hist_mib:.2} MiB");
        }
    }
    black_box(session.revision());
}

fn main() {
    let script = generate_core_script(50_000, false, 0);
    run_timed(
        "core.ass_load.50k_lines",
        25,
        &mut (),
        |_| {},
        |_| {
            let loaded = load_ass(black_box(&script));
            assert_eq!(loaded.document.lines().count(), 50_000);
            black_box(loaded);
        },
    );

    let loaded = load_ass(&script);
    let ids: Vec<LineId> = loaded.document.lines().map(|l| l.id).collect();
    run_timed(
        "core.ass_save.50k_lines",
        SAMPLES,
        &mut (),
        |_| {},
        |_| {
            let out = encode_ass(black_box(&loaded.document), SaveOptions::default());
            assert_eq!(out.len(), script.len());
            black_box(out);
        },
    );

    let tl_script = generate_core_script(50_000, true, 0);
    let tl_loaded = load_ass(&tl_script);
    run_timed(
        "core.ass_save.renderer.tlmode.50k_lines",
        25,
        &mut (),
        |_| {},
        |_| {
            let out = encode_ass(
                black_box(&tl_loaded.document),
                SaveOptions {
                    renderer: true,
                    hide_original_on_video: false,
                },
            );
            assert!(!out.is_empty());
            black_box(out);
        },
    );

    let mut commit_state = (None::<DocumentSession>, COMMITS_BEFORE_NEW_HISTORY, 0usize);
    run_timed(
        "core.edit_session.commit.50k",
        SAMPLES,
        &mut commit_state,
        |(session, since_reset, _)| {
            if *since_reset >= COMMITS_BEFORE_NEW_HISTORY {
                *session = Some(DocumentSession::from_loaded(loaded.clone()));
                *since_reset = 0;
            }
        },
        |(session, since_reset, edit_idx)| {
            commit_one(session.as_mut().unwrap(), &ids, edit_idx);
            *since_reset += 1;
        },
    );

    measure_history("core.edit_session.history.50k", &loaded, &ids, 500);

    let font_script = generate_core_script(50_000, false, 5 * 1024 * 1024);
    let font_loaded = load_ass(&font_script);
    let font_ids: Vec<LineId> = font_loaded.document.lines().map(|l| l.id).collect();
    let mut font_state = (None::<DocumentSession>, 10usize, 0usize);
    run_timed(
        "core.edit_session.commit.50k_fonts",
        SAMPLES,
        &mut font_state,
        |(session, since_reset, _)| {
            if *since_reset >= 10 {
                *session = Some(DocumentSession::from_loaded(font_loaded.clone()));
                *since_reset = 0;
            }
        },
        |(session, since_reset, edit_idx)| {
            commit_one(session.as_mut().unwrap(), &font_ids, edit_idx);
            *since_reset += 1;
        },
    );

    measure_history(
        "core.edit_session.history.50k_fonts",
        &font_loaded,
        &font_ids,
        500,
    );

    let mut undo_session = DocumentSession::from_loaded(loaded.clone());
    let mut undo_idx = 0usize;
    for _ in 0..500 {
        commit_one(&mut undo_session, &ids, &mut undo_idx);
    }
    let mut undo_state = (undo_session, false);
    run_timed(
        "undo.step.50k",
        SAMPLES,
        &mut undo_state,
        |_| {},
        |(session, flip)| {
            let ok = if !*flip {
                session.undo()
            } else {
                session.redo()
            };
            *flip = !*flip;
            assert!(ok);
            black_box(session.revision());
        },
    );

    let scratch = std::env::temp_dir().join(format!("hikari-doc-perf-{}", std::process::id()));
    let _ = fs::create_dir_all(&scratch);
    let path = scratch.join("save50k.ass");
    fs::write(&path, &script).expect("write initial bench file");
    let mut store = DocumentStore::new();
    let doc_id = store
        .activate(load_ass_file_sync(&path, None).expect("load bench file"))
        .expect("activate");
    let mut save_state = (store, 0usize);
    run_timed(
        "document.save_sync.50k",
        20,
        &mut save_state,
        |(store, save_idx)| {
            let id = ids[*save_idx % ids.len()];
            *save_idx += 1;
            let s = store.session_mut(doc_id).unwrap();
            assert!(s.edit_draft_text(id, format!("Saved {}", *save_idx).into_bytes()));
        },
        |(store, _)| {
            let outcome = store.save_sync(doc_id, None, None, false).expect("save");
            assert!(outcome.published());
            assert!(!store.session(doc_id).unwrap().is_dirty());
        },
    );
    let _ = fs::remove_dir_all(&scratch);
}
