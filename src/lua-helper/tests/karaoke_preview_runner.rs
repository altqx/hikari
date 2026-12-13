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
