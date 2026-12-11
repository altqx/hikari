mod karaoke_support;

use hikari_automation::{
    BUILTIN_KARAOKE_TEMPLATER, KaraokePreviewRunner, LuaScriptHost, PreviewRun, RunOutcome,
    ScriptHostState, apply_macro_result, is_karaoke_line, is_preview_service, snapshot_for_macro,
    template_preview_lines, template_preview_snapshot, template_preview_source,
};
use hikari_document::{DocumentSession, SubtitleDocument};
use hikari_lua_protocol::HostService;
use hikari_subtitle::LineId;
use karaoke_support::{
    corpus_dir, fake_measure_reply, helper_path, include_dir, line_text, load_ass_file,
    load_ass_text,
};
use std::collections::BTreeMap;
use std::sync::atomic::{AtomicUsize, Ordering};
use std::sync::{Arc, Mutex, mpsc};
use std::time::{Duration, Instant};

struct PreviewHarness {
    runner: KaraokePreviewRunner,
    asked: Arc<Mutex<Vec<HostService>>>,
}

impl PreviewHarness {
    fn new() -> Self {
        let runner = KaraokePreviewRunner::new(helper_path(), include_dir());
        let asked = Arc::new(Mutex::new(Vec::new()));
        let asked_ref = asked.clone();
        runner.set_service_handler(Arc::new(move |r, reply| {
            asked_ref.lock().unwrap().push(r.service);
            reply(fake_measure_reply(&r));
        }));
        runner.set_script(BUILTIN_KARAOKE_TEMPLATER);
        Self { runner, asked }
    }

    fn preview(&self, doc: &SubtitleDocument, source: LineId) -> Option<PreviewRun> {
        let snapshot = template_preview_snapshot(doc, source, &BTreeMap::new())?;
        let (tx, rx) = mpsc::channel();
        self.runner.run(
            snapshot,
            Box::new(move |p| {
                let _ = tx.send(p);
            }),
        );
        rx.recv_timeout(Duration::from_secs(30)).ok()
    }
}

fn applied(session: &mut DocumentSession) -> BTreeMap<LineId, Vec<String>> {
    let host = LuaScriptHost::new(helper_path(), BUILTIN_KARAOKE_TEMPLATER, include_dir(), 3);
    host.set_service_handler(Some(Arc::new(|r, reply| {
        reply(fake_measure_reply(&r));
    })));
    host.load();
    assert_eq!(
        host.wait_loaded(Duration::from_secs(10)),
        ScriptHostState::Ready,
        "{}",
        host.last_error()
    );
    let snapshot = snapshot_for_macro(session).expect("snapshot");
    assert!(host.run(0, &snapshot, false));
    let (outcome, msg) = host
        .wait_finished(Duration::from_secs(30))
        .expect("finished");
    assert_eq!(outcome, RunOutcome::Ok, "{msg}");
    let res = host.last_result().expect("result");
    apply_macro_result(session, &snapshot, &res, "Apply", "").expect("apply");
    let mut out: BTreeMap<LineId, Vec<String>> = BTreeMap::new();
    for l in session.document().lines() {
        if l.generated_from.0 != 0 {
            out.entry(l.generated_from).or_default().push(line_text(l));
        }
    }
    out
}

// parity: KaraokePreview.APreviewIsWhatApplyWritesForTheLine
#[test]
fn karaoke_preview_a_preview_is_what_apply_writes_for_the_line() {
    let h = PreviewHarness::new();
    for name in [
        "stock-tutorials.ass",
        "km-minimal.ass",
        "stock-modifiers.ass",
        "stock-furigana.ass",
        "stock-inline-fx.ass",
        "ke4.ass",
    ] {
        let doc = load_ass_file(&corpus_dir().join(name));
        let mut session = DocumentSession::new(doc.clone(), false);
        let whole = applied(&mut session);
        let mut previewed = 0;
        for l in doc.lines() {
            if !is_karaoke_line(l) || l.comment {
                continue;
            }
            let p = h.preview(&doc, l.id).expect("preview");
            let result = p
                .result
                .as_ref()
                .unwrap_or_else(|| panic!("{name}: {}", p.error));
            let lines: Vec<String> = template_preview_lines(result, l.id)
                .iter()
                .map(line_text)
                .collect();
            let expected = whole.get(&l.id).cloned().unwrap_or_default();
            assert_eq!(lines, expected, "{name} Line {}", line_text(l));
            previewed += 1;
        }
        assert!(previewed > 0, "{name}");
    }
    let asked = h.asked.lock().unwrap();
    assert!(asked.iter().all(|&s| is_preview_service(s)));
}

// parity: KaraokePreview.ANewerRunReplacesOneInFlight
#[test]
fn karaoke_preview_a_newer_run_replaces_one_in_flight() {
    let h = PreviewHarness::new();
    let doc = load_ass_file(&corpus_dir().join("stock-tutorials.ass"));
    let source = template_preview_source(&doc, None, None).expect("source");
    let snapshot = template_preview_snapshot(&doc, source, &BTreeMap::new()).expect("snapshot");
    let first = Arc::new(AtomicUsize::new(0));
    let second = Arc::new(AtomicUsize::new(0));
    let (tx, rx) = mpsc::channel();
    assert!(h.runner.wait_ready(Duration::from_secs(10)));
    let f1 = first.clone();
    h.runner.run(
        snapshot.clone(),
        Box::new(move |_| {
            f1.fetch_add(1, Ordering::SeqCst);
        }),
    );
    let f2 = second.clone();
    h.runner.run(
        snapshot,
        Box::new(move |p| {
            f2.fetch_add(1, Ordering::SeqCst);
            let _ = tx.send(p);
        }),
    );
    let p = rx
        .recv_timeout(Duration::from_secs(30))
        .expect("second preview");
    assert!(p.result.is_some(), "{}", p.error);
    std::thread::sleep(Duration::from_millis(300));
    assert_eq!(first.load(Ordering::SeqCst), 0);
    assert_eq!(second.load(Ordering::SeqCst), 1);
}

// parity: KaraokePreview.ATemplateThatNeverEndsGivesWayToTheNextEdit
#[test]
fn karaoke_preview_a_template_that_never_ends_gives_way_to_the_next_edit() {
    let h = PreviewHarness::new();
    let head = "[Script Info]\nScriptType: v4.00+\nPlayResX: 1280\nPlayResY: 720\n\n[V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\nStyle: K,Arial,40,&H00FFFFFF,&H000000FF,&H00000000,&H80000000,0,0,0,0,100,100,0,0,1,2,2,8,20,20,20,1\n\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n";
    let endless = load_ass_text(&format!(
        "{head}Comment: 0,0:00:00.00,0:00:05.00,K,,0,0,0,template syl,{{\\fscx!(function() while true do end end)()!}}\nDialogue: 0,0:00:01.00,0:00:03.00,K,,0,0,0,,{{\\k50}}ha{{\\k50}}ru\n"
    ));
    let fixed = load_ass_text(&format!(
        "{head}Comment: 0,0:00:00.00,0:00:05.00,K,,0,0,0,template syl,{{\\fscx120}}\nDialogue: 0,0:00:01.00,0:00:03.00,K,,0,0,0,,{{\\k50}}ha{{\\k50}}ru\n"
    ));
    h.runner.set_grace_period(200);
    assert!(h.runner.wait_ready(Duration::from_secs(10)));
    let endless_done = Arc::new(AtomicUsize::new(0));
    let ed = endless_done.clone();
    let endless_last = endless.lines().last().unwrap().id;
    h.runner.run(
        template_preview_snapshot(&endless, endless_last, &BTreeMap::new())
            .expect("endless snapshot"),
        Box::new(move |_| {
            ed.fetch_add(1, Ordering::SeqCst);
        }),
    );
    std::thread::sleep(Duration::from_millis(200));
    let fixed_last = fixed.lines().last().unwrap().id;
    let p = h.preview(&fixed, fixed_last).expect("fixed preview");
    let res = p.result.as_ref().unwrap_or_else(|| panic!("{}", p.error));
    assert!(!template_preview_lines(res, fixed_last).is_empty());
    assert_eq!(endless_done.load(Ordering::SeqCst), 0);
}

// parity: KaraokePreview.APreviewFitsInAFrame
#[test]
fn karaoke_preview_a_preview_fits_in_a_frame() {
    let h = PreviewHarness::new();
    let doc = load_ass_file(&corpus_dir().join("stock-tutorials.ass"));
    let source = template_preview_source(&doc, None, None).expect("source");
    for _ in 0..3 {
        let p = h.preview(&doc, source).expect("warm");
        assert!(p.result.is_some(), "{}", p.error);
    }
    let mut times = Vec::with_capacity(15);
    for _ in 0..15 {
        let start = Instant::now();
        let p = h.preview(&doc, source).expect("measured");
        times.push(start.elapsed().as_nanos());
        assert!(p.result.is_some(), "{}", p.error);
    }
    times.sort_unstable();
    let median_ms = times[times.len() / 2] as f64 / 1e6;
    assert!(
        median_ms < 1000.0 / 23.976,
        "preview median {median_ms:.2} ms exceeded one 23.976fps frame"
    );
}
