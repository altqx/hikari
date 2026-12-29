mod common;
mod karaoke_support;

use common::{helper_path, include_dir};
use hikari_ass::load_ass;
use hikari_automation::{
    BUILTIN_KARAOKE_TEMPLATER, KaraokePreviewRunner, PreviewRun, RunOutcome, TemplaterRun,
    apply_macro_result, is_karaoke_line, is_preview_service, snapshot_for_macro,
    template_preview_lines, template_preview_snapshot,
};
use hikari_document::{DocumentSession, SubtitleDocument};
use hikari_lua_protocol::{HostService, MacroSnapshot};
use hikari_subtitle::LineId;
use karaoke_support::{corpus_dir, fake_measure_reply, line_text, load_ass_file};
use std::collections::BTreeMap;
use std::sync::{Arc, Mutex, mpsc};
use std::time::Duration;

struct PreviewHarness {
    runner: KaraokePreviewRunner,
    asked: Arc<Mutex<Vec<HostService>>>,
    ready_changes: mpsc::Receiver<()>,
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
        let (ready_changed, ready_changes) = mpsc::channel();
        runner.on_ready_changed(Arc::new(move || {
            let _ = ready_changed.send(());
        }));
        runner.set_script(BUILTIN_KARAOKE_TEMPLATER);
        Self {
            runner,
            asked,
            ready_changes,
        }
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

    fn apply(&self, snapshot: MacroSnapshot, once_started: impl FnOnce()) -> TemplaterRun {
        let (tx, rx) = mpsc::channel();
        self.runner.apply(
            false,
            snapshot,
            Box::new(move |run| {
                let _ = tx.send(run);
            }),
        );
        while !self.runner.ready() {
            self.ready_changes
                .recv_timeout(Duration::from_secs(10))
                .expect("loads");
        }
        once_started();
        rx.recv_timeout(Duration::from_secs(30)).expect("ends")
    }
}

fn applied(session: &mut DocumentSession) -> BTreeMap<LineId, Vec<String>> {
    let snapshot = snapshot_for_macro(session).expect("snapshot");
    let h = PreviewHarness::new();
    let run = h.apply(snapshot.clone(), || {});
    assert_eq!(run.outcome, RunOutcome::Ok, "{}", run.message);
    let res = run.result.expect("result");
    apply_macro_result(session, &snapshot, &res, "Apply", "").expect("apply");
    let mut out: BTreeMap<LineId, Vec<String>> = BTreeMap::new();
    for l in session.document().lines() {
        if l.generated_from().0 != 0 {
            out.entry(l.generated_from())
                .or_default()
                .push(line_text(l));
        }
    }
    out
}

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

fn karaoke_script(template: &str) -> MacroSnapshot {
    let script = format!(
        "[V4+ Styles]\n\
        Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n\
        Style: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n\
        \n\
        [Events]\n\
        Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
        Dialogue: 0,0:00:00.00,0:00:03.00,Default,,0,0,0,karaoke,{{\\k50}}Ha\n\
        Comment: 0,0:00:00.00,0:00:00.00,Default,,0,0,0,{template}\n"
    );
    let document = SubtitleDocument::new(load_ass(script.as_bytes()).document);
    snapshot_for_macro(&mut DocumentSession::new(document, false)).expect("snapshot")
}

#[test]
fn an_apply_logs_the_problem_its_report_counts() {
    let h = PreviewHarness::new();
    let (tx, rx) = mpsc::channel();
    h.runner.on_logged(Arc::new(move |text, _| {
        let _ = tx.send(text);
    }));
    let run = h.apply(karaoke_script("template syl,!nope()!"), || {});
    assert_eq!(run.outcome, RunOutcome::Ok, "{}", run.message);
    let log: String = rx.try_iter().collect();
    assert!(log.contains("nope"), "{log}");
}

#[test]
fn a_stopped_apply_ends_without_a_result() {
    let snapshot = karaoke_script(
        "code once,while true do end\n\
        Comment: 0,0:00:00.00,0:00:00.00,Default,,0,0,0,template syl,{\\bord1}",
    );
    let h = PreviewHarness::new();
    let run = h.apply(snapshot, || h.runner.stop());
    assert!(
        matches!(
            run.outcome,
            RunOutcome::Cancelled | RunOutcome::ForceStopped
        ),
        "{:?}: {}",
        run.outcome,
        run.message
    );
    assert!(run.result.is_none());
}
