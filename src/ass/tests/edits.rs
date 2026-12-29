mod common;

use common::{Golden, dump, inputs, repository_root};
use hikari_ass::{SaveOptions, encode_ass, load_ass};
use hikari_subtitle::{
    Arranged, AttachedFontSections, AttachmentKind, Document, DocumentTime, Line, LineId,
    PropertySlot, Record, SharedLine, StyleSlot,
};
use std::collections::BTreeSet;
use std::sync::Arc;

struct Versions(u64);

impl Versions {
    fn next(&mut self) -> u64 {
        self.0 += 1;
        self.0
    }
}

type SharedDocument = Document<SharedLine>;

fn new_line(words: &str, start_ms: i64, versions: &mut Versions) -> SharedLine {
    let mut line = Line {
        style: b"Default".into(),
        text: words.as_bytes().to_vec(),
        ..Line::default()
    };
    line.start.value = DocumentTime::from_microseconds(start_ms * 1000);
    line.end.value = DocumentTime::from_microseconds((start_ms + 1_500) * 1000);
    line.change_version = versions.next();
    SharedLine::new(line)
}

fn ids(document: &SharedDocument) -> Vec<LineId> {
    document.lines().map(|line| line.id).collect()
}

fn edit(
    document: &mut SharedDocument,
    id: LineId,
    version: Option<u64>,
    change: impl FnOnce(&mut Line),
) -> bool {
    let Some(existing) = document.line(id) else {
        return false;
    };
    let mut line = (**existing).clone();
    change(&mut line);
    line.edited = true;
    if let Some(version) = version {
        line.change_version = version;
    }
    document.replace_line(SharedLine::new(line))
}

fn first_style_fields(document: &SharedDocument) -> Vec<Vec<u8>> {
    document
        .parts()
        .sections
        .iter()
        .flat_map(|section| section.records.iter())
        .find_map(|record| match record {
            Record::Style(style) => Some(style.fields.clone()),
            _ => None,
        })
        .unwrap_or_default()
}

fn style_count(document: &SharedDocument) -> usize {
    document
        .parts()
        .sections
        .iter()
        .flat_map(|section| section.records.iter())
        .filter(|record| matches!(record, Record::Style(_)))
        .count()
}

/// `runEditScript` in tests/core/document_golden_tests.cpp, step for step.
fn run_edit_script(document: &mut SharedDocument, v: &mut Versions) -> String {
    let mut results = String::new();
    let mut note = |step: &str, ok: bool| results.push_str(&format!("{step} {}\n", u8::from(ok)));

    if document.lines().next().is_none() {
        let line = new_line("Appended to an empty script", 0, v);
        note("appendLine", document.append_line(&line).is_some());
    }
    let mut lines = ids(document);
    if let (Some(&first), Some(&last)) = (lines.first(), lines.last()) {
        let version = v.next();
        note(
            "setLineText",
            edit(document, first, Some(version), |l| {
                l.text = "Golden \u{e9}dit {\\i1}one{\\i0}".into()
            }),
        );
        let line = new_line("Inserted after", 1_000, v);
        note(
            "insertLineAfter",
            document.insert_line_after(first, &line).is_some(),
        );
        let line = new_line("Inserted before", 2_000, v);
        note(
            "insertLineBefore",
            document.insert_line_before(last, &line).is_some(),
        );
        let version = v.next();
        note(
            "setLineUnconfirmed",
            edit(document, first, Some(version), |l| l.unconfirmed = true),
        );
        let version = v.next();
        let marked = document.line(last).map(|l| {
            let mut line = (**l).clone();
            line.change_version = version;
            SharedLine::new(line)
        });
        note(
            "markLineChanged",
            marked.is_some_and(|l| document.replace_line(l)),
        );
    }
    if lines.len() >= 2 {
        let version = v.next();
        note(
            "editLine",
            edit(document, lines[1], Some(version), |line| {
                line.comment = !line.comment;
                line.layer.lexeme = b"3".into();
                line.layer.value = 3;
                line.style = b"Golden".into();
                line.actor = b"Gate".to_vec();
                line.margin_left.lexeme = b"12".into();
                line.margin_left.value = 12;
                line.effect = b"Banner;10".to_vec();
                line.start.value = DocumentTime::from_microseconds(61_230_000);
                line.set_translation(b"Traduit".to_vec());
            }),
        );
        note(
            "editLine kept",
            edit(document, lines[1], None, |line| {
                line.actor.extend_from_slice(b" kept")
            }),
        );
    }
    if lines.len() >= 3 {
        note("removeLine", document.remove_line(lines[2]));
    }
    if lines.len() >= 4 {
        note("moveLine", document.move_line(lines[3], Some(lines[0])));
        note("moveLine end", document.move_line(lines[0], None));
    }
    let mut visited = 0;
    let edited = document.update_lines(|line| {
        visited += 1;
        if (visited - 1) % 5 != 0 {
            return None;
        }
        let mut line = (**line).clone();
        line.text.extend_from_slice(b"{\\b1}");
        line.edited = true;
        line.change_version = v.next();
        Some(SharedLine::new(line))
    });
    note("editLines", edited > 0);
    let mut seen = 0;
    note(
        "removeLinesIf",
        document.remove_lines_if(|_| {
            seen += 1;
            seen % 7 == 0
        }) > 0,
    );

    lines = ids(document);
    let mut order: Vec<Arranged<SharedLine>> =
        lines.iter().rev().map(|id| Arranged::Keep(*id)).collect();
    let middle = order.len() / 2;
    order.insert(middle, Arranged::New(new_line("Arranged in", 3_000, v)));
    note("arrangeLines", document.arrange_lines(order));

    note(
        "setScriptInfo",
        document.set_script_info(b"Title", b"Golden".to_vec()),
    );
    note(
        "setScriptInfo new",
        document.set_script_info(b"GoldenKey", b"value".to_vec()),
    );
    note(
        "removeScriptInfo",
        document.remove_script_info(b"ScaledBorderAndShadow"),
    );

    let mut style = first_style_fields(document);
    note(
        "appendStyle",
        document.append_style(vec![
            b"GoldenStyle".to_vec(),
            b"Arial".to_vec(),
            b"40".to_vec(),
        ]),
    );
    if !style.is_empty() {
        if style.len() > 2 {
            style[2] = b"77".to_vec();
        }
        note("editStyle", document.edit_style(0, style));
    }
    let n = style_count(document);
    if n > 0 {
        let slots: Vec<StyleSlot> = (0..n)
            .rev()
            .map(|i| StyleSlot {
                from: Some(i),
                fields: None,
            })
            .collect();
        note("rearrangeStyles", document.rearrange_styles(&slots));
    }
    note("removeStyle", document.remove_style(b"GoldenStyle"));
    note(
        "rearrangeScriptInfo",
        document.rearrange_script_info(&[
            PropertySlot {
                from: Some(0),
                property: None,
            },
            PropertySlot {
                from: None,
                property: Some((b"Added".to_vec(), b"1".to_vec())),
            },
        ]),
    );

    note(
        "setHikariProperty",
        document.set_hikari_property(b"golden", b"1".to_vec()),
    );
    note(
        "setProjectGarbage",
        document.set_project_garbage(b"Video File", b"golden.mkv".to_vec()),
    );
    note(
        "removeProjectGarbage",
        document.remove_project_garbage(b"Audio File"),
    );

    let font: Vec<u8> = (0..200u32).map(|i| (i * 37 % 256) as u8).collect();
    note(
        "addAttachment",
        document.add_attachment(AttachmentKind::Font, b"golden_0.ttf", &font),
    );
    if document.attachment_count() > 1 {
        note("removeAttachment", document.remove_attachment(0));
    }
    results
}

#[test]
fn the_document_matches_the_edit_goldens() {
    let mut differences = Vec::new();
    for input in inputs() {
        let bytes = std::fs::read(repository_root().join(&input)).expect("the input");
        let golden = Golden::read(&input, &bytes);
        let mut document = Document::new(load_ass(&bytes).document);
        let results = run_edit_script(&mut document, &mut Versions(0));
        let checks: [(&str, Vec<u8>); 4] = [
            ("edit-results", results.into_bytes()),
            ("edited", dump(document.parts(), &[])),
            (
                "edited-save",
                encode_ass(document.parts(), SaveOptions::default()),
            ),
            (
                "edited-renderer",
                encode_ass(
                    document.parts(),
                    SaveOptions {
                        renderer: true,
                        ..SaveOptions::default()
                    },
                ),
            ),
        ];
        for (name, ours) in checks {
            if ours != golden.entry(name) {
                differences.push(format!("{input}: {name}"));
            }
        }
    }
    assert!(
        differences.is_empty(),
        "differences from the C++ edit goldens: {differences:#?}"
    );
}

#[test]
fn an_undo_step_shares_the_records_it_did_not_change() {
    let mut script = String::from("[Script Info]\nScriptType: v4.00+\n\n[Events]\n");
    for i in 0..5_000 {
        script.push_str(&format!(
            "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,Line {i}\n"
        ));
    }
    let before = Document::new(load_ass(script.as_bytes()).document);
    let mut after = before.clone();
    let id = after
        .lines()
        .nth(2_500)
        .map(|line| line.id)
        .expect("a Line");
    let mut versions = Versions(0);
    assert!(edit(&mut after, id, Some(versions.next()), |line| line
        .text =
        b"Edited".to_vec()));
    let events = |d: &SharedDocument| {
        d.parts()
            .sections
            .iter()
            .find(|s| s.records.len() > 1_000)
            .cloned()
            .expect("events")
    };
    let (old, new) = (events(&before), events(&after));
    assert_eq!(
        new.records.shares_chunks_with(&old.records),
        old.records.chunk_count() - 1
    );
    assert_eq!(
        after.take_touched().lines.into_iter().collect::<Vec<_>>(),
        vec![id]
    );
    assert_eq!(after.row(id), Some(2_500));
}

#[test]
fn an_undo_step_shares_the_sections_it_did_not_change() {
    let mut script =
        String::from("[Script Info]\nScriptType: v4.00+\n\n[Fonts]\nfontname: a_0.ttf\n");
    for _ in 0..1_000 {
        script.push_str(&format!("[{}\n", "M".repeat(79)));
    }
    script.push_str("\n[Events]\nDialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,Line\n");
    let before = Document::new(load_ass(script.as_bytes()).document);
    assert!(before.parts().sections.len() > 1_000);
    let mut after = before.clone();
    let id = after.lines().next().map(|line| line.id).expect("a Line");
    assert!(edit(&mut after, id, None, |line| line.text = b"Edited".to_vec()));
    let unshared = after
        .parts()
        .sections
        .iter()
        .zip(before.parts().sections.iter())
        .filter(|(a, b)| !Arc::ptr_eq(a, b))
        .count();
    assert_eq!(unshared, 1);
    assert!(after.bytes_not_shared_with(&before, &BTreeSet::from([id])) < 16 * 1024);
}

fn generated(lines: usize) -> SharedDocument {
    let mut script = String::from("[Script Info]\nScriptType: v4.00+\n\n[Events]\n");
    for i in 0..lines {
        script.push_str(&format!(
            "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,Line {i}\n"
        ));
    }
    Document::new(load_ass(script.as_bytes()).document)
}

#[test]
fn a_hundred_commits_share_every_unchanged_line() {
    use hikari_subtitle::{History, StepSelection, lines_touched};
    let mut history = History::new(generated(50_000), b"Open".to_vec());
    let ids: Vec<LineId> = history.document().lines().map(|line| line.id).collect();
    let mut versions = Versions(0);
    for step in 0..100 {
        let mut next = history.document().clone();
        let id = ids[step * 7_919 % ids.len()];
        assert!(edit(&mut next, id, Some(versions.next()), |line| line
            .text =
            format!("Edit {step}").into_bytes()));
        let selection = StepSelection {
            active: Some(id),
            ..StepSelection::default()
        };
        history.push(next, b"Edit Line".to_vec(), selection, None);
        let current = history.current();
        assert_eq!(current.touched.lines, 1);
        assert_eq!(current.touched.row, step * 7_919 % ids.len() + 1);
        assert_eq!(current.active_row, current.touched.row);
        let before = &history
            .step(history.cursor() - 1)
            .expect("the step before")
            .document;
        assert_eq!(lines_touched(before, &current.document), current.touched);
    }
    assert_eq!(history.len(), 101);
    let one_chunk = 256 * std::mem::size_of::<Record<SharedLine>>();
    assert!(
        history.history_bytes() <= 100 * (one_chunk + 4 * 1024),
        "{} bytes",
        history.history_bytes()
    );
}

#[test]
fn the_budget_drops_old_steps_but_keeps_twenty() {
    use hikari_subtitle::{History, MIN_STEPS, StepSelection};
    let mut history = History::new(generated(2_000), b"Open".to_vec()).with_budget(1);
    for step in 0..30 {
        let mut next = history.document().clone();
        let id = next.lines().nth(step).map(|line| line.id).expect("a Line");
        assert!(edit(&mut next, id, None, |line| line.text = b"x".to_vec()));
        history.push(next, b"Edit".to_vec(), StepSelection::default(), None);
    }
    assert_eq!(history.len(), MIN_STEPS);
    assert_eq!(history.dropped_steps(), 31 - MIN_STEPS);
    assert_eq!(history.cursor(), MIN_STEPS - 1);
}

#[test]
fn moves_are_counted_as_the_cpp_diff_counts_them() {
    use hikari_subtitle::{History, StepSelection, lines_touched};
    let mut history = History::new(generated(1_000), b"Open".to_vec());
    let mut next = history.document().clone();
    let ids: Vec<LineId> = next.lines().map(|line| line.id).collect();
    assert!(next.move_line(ids[10], Some(ids[500])));
    assert!(next.remove_line(ids[20]));
    history.push(next, b"Move".to_vec(), StepSelection::default(), None);
    let before = &history.step(0).expect("step 0").document;
    let current = history.current();
    assert_eq!(current.touched, lines_touched(before, &current.document));
    assert_eq!(current.touched.lines, 2);
}

#[test]
fn only_a_change_to_the_attached_fonts_changes_their_sections() {
    let mut versions = Versions(0);
    let script = b"[Script Info]\nScriptType: v4.00+\n\n[Events]\n\
        Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
        Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,First\n";
    let mut doc: SharedDocument = Document::new(load_ass(script).document);
    assert!(AttachedFontSections::of(doc.parts()).is_none());

    assert!(doc.add_attachment(AttachmentKind::Font, b"a.ttf", b"ABC"));
    let attached = AttachedFontSections::of(doc.parts());
    assert!(attached.is_some());

    let first = doc.lines().next().expect("line").id;
    assert!(edit(&mut doc, first, None, |line| line.text = b"Typed".to_vec()));
    assert!(
        doc.insert_line_after(first, &new_line("Next", 3_000, &mut versions))
            .is_some()
    );
    assert!(doc.set_script_info(b"Title", b"New".to_vec()));
    assert!(AttachedFontSections::of(doc.parts()) == attached);

    assert!(doc.remove_attachment(0));
    assert!(doc.add_attachment(AttachmentKind::Font, b"a.ttf", b"XYZ"));
    assert!(AttachedFontSections::of(doc.parts()) != attached);
}
