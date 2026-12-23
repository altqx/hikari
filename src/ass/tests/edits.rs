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
        style: b"Default".to_vec(),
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
                line.layer.lexeme = b"3".to_vec();
                line.layer.value = 3;
                line.style = b"Golden".to_vec();
                line.actor = b"Gate".to_vec();
                line.margin_left.lexeme = b"12".to_vec();
                line.margin_left.value = 12;
                line.effect = b"Banner;10".to_vec();
                line.start.value = DocumentTime::from_microseconds(61_230_000);
                line.translation = b"Traduit".to_vec();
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

fn assert_only_line_matches_remove(doc: &SharedDocument, id: LineId) {
    let fast = doc.only_line(id);
    let mut legacy = doc.clone();
    legacy.remove_lines_if(|line| line.id != id);
    for options in [
        SaveOptions {
            hide_original_on_video: false,
            renderer: false,
        },
        SaveOptions {
            hide_original_on_video: false,
            renderer: true,
        },
        SaveOptions {
            hide_original_on_video: true,
            renderer: false,
        },
        SaveOptions {
            hide_original_on_video: true,
            renderer: true,
        },
    ] {
        assert_eq!(
            encode_ass(fast.parts(), options),
            encode_ass(legacy.parts(), options)
        );
    }
}

#[test]
fn only_line_shares_line_free_sections_and_tracks_header_edits() {
    let script = "[Script Info]\nScriptType: v4.00+\n\n\
                  [V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n\
                  Style: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n\n\
                  [Events]\n\
                  Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,Line 0\n\
                  Dialogue: 0,0:00:02.00,0:00:03.00,Default,,0,0,0,,Line 1\n";
    let mut doc = Document::new(load_ass(script.as_bytes()).document);
    let target = doc.lines().nth(1).expect("target line").id;
    let first = doc.only_line(target);
    assert_eq!(first.parts().sections.len(), 3);
    assert!(Arc::ptr_eq(
        &(*first.parts().sections)[0],
        &(*doc.parts().sections)[0]
    ));
    assert!(Arc::ptr_eq(
        &(*first.parts().sections)[1],
        &(*doc.parts().sections)[1]
    ));
    assert!(!Arc::ptr_eq(
        &(*first.parts().sections)[2],
        &(*doc.parts().sections)[2]
    ));

    assert!(doc.set_script_info(b"ScriptType", b"v4.00+".to_vec()));
    let after_noop = doc.only_line(target);
    assert!(Arc::ptr_eq(
        &(*after_noop.parts().sections)[0],
        &(*first.parts().sections)[0]
    ));

    assert!(doc.set_script_info(b"ScriptType", b"v4.00++".to_vec()));
    let after_edit = doc.only_line(target);
    assert!(!Arc::ptr_eq(
        &(*after_edit.parts().sections)[0],
        &(*first.parts().sections)[0]
    ));
    assert!(Arc::ptr_eq(
        &(*after_edit.parts().sections)[0],
        &(*doc.parts().sections)[0]
    ));
    assert!(Arc::ptr_eq(
        &(*after_edit.parts().sections)[1],
        &(*doc.parts().sections)[1]
    ));
    assert_eq!(
        after_edit.script_info(b"ScriptType"),
        Some(b"v4.00++".as_slice())
    );
}

#[test]
fn only_line_matches_clone_and_remove_across_sections_and_options() {
    let rich = concat!(
        "\u{FEFF}[Script Info]\r\n",
        "; leading comment\r\n",
        "ScriptType: v4.00+\r\n",
        "PlayResX: 1920\r\n",
        "PlayResY: 1080\r\n",
        "TLMode: Yes\r\n",
        "TLMode Style: TLMode Original\r\n",
        "\r\n",
        "[Aegisub Project Garbage]\r\n",
        "Last Style Storage: Default\r\n",
        "\r\n",
        "[V4+ Styles]\r\n",
        "Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\r\n",
        "Style: Default,Arial,40,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\r\n",
        "Style: TLMode Original,Arial,30,&H00FFFF00,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,1,0,8,10,10,10,1\r\n",
        "\r\n",
        "[Events]\r\n",
        "Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\r\n",
        "; comment before first line\r\n",
        "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,{=0}{\\pos(100,200)}First\r\n",
        "; comment between lines\r\n",
        "Dialogue: 0,0:00:02.00,0:00:03.00,TLMode Original,,0,0,0,,Original two\r\n",
        "Dialogue: 0,0:00:02.00,0:00:03.00,Default,,0,0,0,,Translated two\r\n",
        "\r\n",
        "[Events]\r\n",
        "Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\r\n",
        "Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,{\\k20}Ka{\\k30}ra\r\n",
        "Dialogue: 0,0:00:04.00,0:00:05.00,Default,,0,0,0,,{\\p1}m 0 0 l 10 0 10 10{\\p0}\r\n",
        "\r\n",
        "[Hikari]\r\n",
        "note=keep\r\n",
        "\r\n",
        "[Aegisub Extradata]\r\n",
        "Data: 0,k,eVal\r\n",
        "Data: 1,unused,eOther\r\n",
        "\r\n",
        "[Fonts]\r\n",
        "fontname: fake.ttf\r\n",
        "!!!!\r\n",
        "[fake-continuation]\r\n",
        "!!!!\r\n",
        "\r\n",
        "[Graphics]\r\n",
        "filename: fake.png\r\n",
        "!!!!\r\n",
    );
    let doc = Document::new(load_ass(rich.as_bytes()).document);
    let all = ids(&doc);
    assert_eq!(all.len(), 4);
    for id in all {
        assert_only_line_matches_remove(&doc, id);
    }
    assert_only_line_matches_remove(&doc, LineId(99_999));
}

#[test]
fn only_line_reflects_header_style_attachment_and_line_mutations() {
    let mut doc = Document::new(
        load_ass(
            concat!(
                "[Script Info]\nScriptType: v4.00+\nPlayResX: 1920\n\n",
                "[Aegisub Project Garbage]\nLast Style Storage: Default\n\n",
                "[V4+ Styles]\nFormat: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n",
                "Style: Default,Arial,40,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n\n",
                "[Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
                "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,Line 0\n",
                "Dialogue: 0,0:00:02.00,0:00:03.00,Default,,0,0,0,,Line 1\n",
                "Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,Line 2\n",
            )
            .as_bytes(),
        )
        .document,
    );
    let all = ids(&doc);
    let first = all[0];
    let mid = all[1];
    assert_only_line_matches_remove(&doc, first);
    assert_only_line_matches_remove(&doc, mid);

    assert!(doc.set_script_info(b"PlayResX", b"1280".to_vec()));
    assert_only_line_matches_remove(&doc, mid);

    assert!(doc.set_hikari_property(b"note", b"v1".to_vec()));
    assert_only_line_matches_remove(&doc, mid);
    assert!(doc.set_hikari_property(b"note", b"v2".to_vec()));
    assert_only_line_matches_remove(&doc, mid);

    assert!(doc.set_project_garbage(b"Last Style Storage", b"Custom".to_vec()));
    assert_only_line_matches_remove(&doc, mid);

    assert!(
        doc.edit_style(
            0,
            [
                "Default",
                "Tahoma",
                "36",
                "&H00FFFFFF",
                "&H000000FF",
                "&H00000000",
                "&H00000000",
                "0",
                "0",
                "0",
                "0",
                "100",
                "100",
                "0",
                "0",
                "1",
                "2",
                "2",
                "2",
                "10",
                "10",
                "10",
                "1",
            ]
            .into_iter()
            .map(|s| s.as_bytes().to_vec())
            .collect(),
        )
    );
    assert_only_line_matches_remove(&doc, mid);

    assert!(edit(&mut doc, mid, None, |line| {
        line.text = b"Updated middle".to_vec();
    }));
    assert_only_line_matches_remove(&doc, mid);

    let mut added = (**doc.line(mid).expect("mid")).clone();
    added.text = b"Inserted line".to_vec();
    let inserted = doc
        .insert_line_after(mid, &SharedLine::new(added))
        .expect("inserted");
    assert_only_line_matches_remove(&doc, inserted);
    assert_only_line_matches_remove(&doc, mid);

    assert!(doc.remove_line(first));
    assert_only_line_matches_remove(&doc, first);
    assert_only_line_matches_remove(&doc, inserted);

    assert!(doc.add_attachment(AttachmentKind::Font, b"extra.ttf", b"ABC"));
    assert_only_line_matches_remove(&doc, inserted);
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
