#![forbid(unsafe_code)]

use std::cell::RefCell;
use std::collections::BTreeMap;
use std::hint::black_box;
use std::path::PathBuf;

use hikari_ass::load_ass;
use hikari_document::{DocumentSession, LineId, Selection, SubtitleDocument};
use hikari_editor_core::{EditorTextRole, LineEditorState, MarginSlot};
use hikari_perf::bench::{
    BenchSpec, BenchUnit, BenchmarkResult, run_with_setup, wants_workload, write_report,
};
use hikari_perf::host;

const KEYSTROKES_PER_COMMIT: usize = 50;

fn keystroke_document(lines: usize) -> SubtitleDocument {
    let mut s = String::with_capacity(lines * 96 + 512);
    s.push_str(
        "[Script Info]\nScriptType: v4.00+\n\n[V4+ Styles]\n\
         Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, \
         Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, \
         Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n",
    );
    for name in ["Default", "Top", "Sign"] {
        s.push_str("Style: ");
        s.push_str(name);
        s.push_str(
            ",Arial,48,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n",
        );
    }
    s.push_str(
        "\n[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
    );
    for i in 0..lines {
        s.push_str("Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{\\i1}line ");
        s.push_str(&i.to_string());
        s.push_str("{\\i0} text\n");
    }
    SubtitleDocument::new(load_ass(s.as_bytes()).document)
}

fn read_all_editor_properties(editor: &LineEditorState) -> usize {
    let mut acc = 0usize;
    acc ^= usize::from(editor.has_line());
    acc ^= usize::from(editor.editable());
    acc ^= usize::from(editor.show_tags());
    acc ^= usize::from(editor.show_as_it_was());
    acc ^= usize::from(editor.changed_since_active());
    acc ^= editor.text().len();
    acc ^= usize::from(editor.translation_mode());
    acc ^= editor.translation_text().len();
    acc ^= editor.start_text().len();
    acc ^= editor.end_text().len();
    acc ^= editor.duration_text().len();
    acc ^= editor.margin_text(MarginSlot::Left).len();
    acc ^= editor.margin_text(MarginSlot::Right).len();
    acc ^= editor.margin_text(MarginSlot::Vertical).len();
    acc ^= editor.layer_text().len();
    acc ^= usize::from(editor.comment());
    acc ^= usize::from(editor.unconfirmed());
    acc ^= editor.style().len();
    acc ^= editor.style_names().len();
    acc ^= editor.style_index().unwrap_or(0);
    acc ^= editor.actor().len();
    acc ^= editor.effect().len();
    acc ^= editor.actors().len();
    acc ^= editor.effects().len();
    acc ^= editor.alignment_index().unwrap_or(0);
    acc ^= usize::from(editor.alignment_mixed());
    acc ^= editor.cps() as usize;
    acc ^= editor.measures().wrap_counts.len();
    acc ^= usize::from(editor.chars_warning());
    acc ^= usize::from(editor.cps_warning());
    acc ^= usize::from(editor.cps_error());
    acc ^= editor.syntax_runs(EditorTextRole::Original).len();
    acc ^= usize::from(editor.start_warning());
    acc ^= usize::from(editor.end_warning());
    acc ^= usize::from(editor.duration_warning());
    acc ^= usize::from(editor.frames_available());
    acc ^= usize::from(editor.frames_shown());
    acc ^= usize::from(editor.ass_fields());
    acc ^= usize::from(editor.has_end());
    acc
}

fn bench_keystrokes(lines: usize) -> BenchmarkResult {
    let mut session = DocumentSession::new(keystroke_document(lines), false);
    let spread: Vec<LineId> = session.document().lines().map(|l| l.id).collect();
    session.set_selection(Selection::single(spread[0]));
    let mut editor = LineEditorState::new();
    editor.reload_from_session(&session);

    let state = RefCell::new((session, editor, 0usize));
    let spec = BenchSpec::standard(
        format!("ui.editor.keystroke.{}k", lines / 1000),
        BenchUnit::Us,
    );
    let mut result = run_with_setup(
        &spec,
        || {
            let mut guard = state.borrow_mut();
            let (session, editor, keys) = &mut *guard;
            if *keys > 0 && (*keys).is_multiple_of(KEYSTROKES_PER_COMMIT) {
                session.commit_draft();
                let line = spread[(*keys / KEYSTROKES_PER_COMMIT * 7_919) % spread.len()];
                session.set_selection(Selection::single(line));
                let _ = session.drain_events();
                editor.reload_from_session(session);
            }
            let mut next = String::with_capacity(editor.text().len() + 1);
            next.push_str(editor.text());
            next.push('x');
            next
        },
        |next| {
            let mut guard = state.borrow_mut();
            let (session, editor, keys) = &mut *guard;
            let caret = next.encode_utf16().count();
            editor.text_edited(session, &next, caret);
            *keys += 1;
            black_box(read_all_editor_properties(editor))
        },
    )
    .expect("editor keystroke bench succeeds");

    result.observations =
        BTreeMap::from([("keystrokesPerCommit".into(), KEYSTROKES_PER_COMMIT as f64)]);
    println!(
        "{}: p50={:.2} us  p95={:.2} us  max={:.2} us  spread={:.1}%",
        result.name, result.p50, result.p95, result.max, result.p95_spread_percent
    );
    result
}

fn main() {
    let mut out_path: Option<PathBuf> = None;
    let mut only: Option<String> = None;
    let mut args = std::env::args().skip(1);
    while let Some(arg) = args.next() {
        match arg.as_str() {
            "--out" => out_path = args.next().map(PathBuf::from),
            "--only" => only = args.next(),
            "--bench" => {}
            _ => {}
        }
    }

    let mut results = Vec::new();
    for lines in [5_000usize, 50_000, 200_000] {
        let name = format!("ui.editor.keystroke.{}k", lines / 1000);
        if wants_workload(only.as_deref(), &name) {
            results.push(bench_keystrokes(lines));
        }
    }

    if let Some(path) = out_path {
        let host = host::current();
        write_report(&path, &host, true, results).expect("write perf report");
    }
}
