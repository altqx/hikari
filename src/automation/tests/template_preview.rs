use hikari_ass::load_ass;
use hikari_automation::*;
use hikari_document::{Selection, SubtitleDocument};
use hikari_lua_protocol::{HostService, MacroDialogueLine, MacroResult};
use hikari_subtitle::{DocumentTime, Line, LineId, Record, SharedLine, TimeField};
use std::collections::{BTreeMap, BTreeSet};

const SONG: &str = "\
[Script Info]\n\
Title: song\n\
ScriptType: v4.00+\n\
\n\
[V4+ Styles]\n\
Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n\
Style: Romaji,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,8,10,10,10,1\n\
Style: Kanji,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n\
\n\
[Events]\n\
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
Comment: 0,0:00:00.00,0:00:00.00,Romaji,,0,0,0,code once,x = 1\n\
Comment: 0,0:00:00.00,0:00:00.00,Romaji,,0,0,0,Template syl noblank,{\\pos($x,$y)}\n\
Comment: 0,0:00:00.00,0:00:00.00,Romaji,,0,0,0,templates,not a template\n\
Dialogue: 0,0:00:00.00,0:00:00.00,Romaji,,0,0,0,template,a Dialogue is no template\n\
Comment: 0,0:00:01.00,0:00:03.00,Romaji,,0,0,0,karaoke,{\\k50}ha{\\k50}ru\n\
Dialogue: 0,0:00:01.00,0:00:03.00,Romaji,,0,0,0,fx,{\\pos(1,2)}ha\n\
Dialogue: 0,0:00:01.00,0:00:03.00,Romaji,,0,0,0,fx,{\\pos(3,2)}ru\n\
Dialogue: 0,0:00:04.00,0:00:06.00,Romaji,,0,0,0,,{\\k50}ka{\\k50}ze\n\
Dialogue: 0,0:00:04.00,0:00:06.00,Romaji,,0,0,0,fx,{\\pos(1,2)}ka\n\
Comment: 0,0:00:07.00,0:00:09.00,Kanji,,0,0,0,Karaoke,{\\k50}na{\\k50}tsu\n\
Dialogue: 0,0:00:07.00,0:00:09.00,Kanji,,0,0,0,note,plain dialogue\n";

fn load_doc(text: &str) -> SubtitleDocument {
    SubtitleDocument::new(load_ass(text.as_bytes()).document)
}

fn edit_line(doc: &mut SubtitleDocument, id: LineId, f: impl FnOnce(&mut Line)) {
    let existing = (**doc.line(id).expect("line")).clone();
    let mut updated = existing;
    f(&mut updated);
    assert!(doc.replace_line(SharedLine::new(updated)));
}

fn fixture() -> (SubtitleDocument, Vec<LineId>) {
    let mut doc = load_doc(SONG);
    let ids: Vec<LineId> = doc.lines().map(|l| l.id).collect();
    edit_line(&mut doc, ids[5], |l| l.generated_from = ids[4]);
    edit_line(&mut doc, ids[6], |l| l.generated_from = ids[4]);
    edit_line(&mut doc, ids[8], |l| l.generated_from = ids[7]);
    (doc, ids)
}

fn line_at(doc: &SubtitleDocument, idx: usize) -> Line {
    (**doc.lines().nth(idx).unwrap()).clone()
}

fn texts_of(doc: &SubtitleDocument) -> Vec<String> {
    doc.lines()
        .map(|l| String::from_utf8_lossy(&l.text).into_owned())
        .collect()
}

// parity: TemplatePreview.TemplateAndCodeLinesAreTheTemplatersOwn
#[test]
fn template_and_code_lines_are_the_templaters_own() {
    let (doc, _) = fixture();
    assert_eq!(
        template_kind_of(&line_at(&doc, 0)),
        Some(TemplateKind::Code)
    );
    assert_eq!(
        template_kind_of(&line_at(&doc, 1)),
        Some(TemplateKind::Template)
    );
    assert_eq!(template_kind_of(&line_at(&doc, 2)), None);
    assert_eq!(template_kind_of(&line_at(&doc, 3)), None);
    assert_eq!(template_kind_of(&line_at(&doc, 4)), None);
}

// parity: TemplatePreview.KaraokeAndGeneratedLinesAreTheTemplatersOwn
#[test]
fn karaoke_and_generated_lines_are_the_templaters_own() {
    let (doc, _) = fixture();
    assert!(is_karaoke_line(&line_at(&doc, 4)));
    assert!(is_karaoke_line(&line_at(&doc, 7)));
    assert!(is_karaoke_line(&line_at(&doc, 9)));
    assert!(!is_karaoke_line(&line_at(&doc, 10)));
    assert!(!is_karaoke_line(&line_at(&doc, 1)));
    assert!(is_generated_line(&line_at(&doc, 5)));
    assert!(!is_generated_line(&line_at(&doc, 4)));
    assert!(!is_generated_line(&line_at(&doc, 10)));
}

// parity: TemplatePreview.TheSourceFollowsTheActiveKaraokeLine
#[test]
fn the_source_follows_the_active_karaoke_line() {
    let (doc, ids) = fixture();
    assert_eq!(
        template_preview_source(&doc, Some(ids[7]), Some(ids[4])),
        Some(ids[7])
    );
    assert_eq!(
        template_preview_source(&doc, Some(ids[8]), None),
        Some(ids[7])
    );
    assert_eq!(
        template_preview_source(&doc, Some(ids[1]), Some(ids[9])),
        Some(ids[9])
    );
    assert_eq!(
        template_preview_source(&doc, Some(ids[10]), Some(ids[1])),
        Some(ids[4])
    );
    assert_eq!(template_preview_source(&doc, None, None), Some(ids[4]));

    let none = load_doc(
        "[Script Info]\nScriptType: v4.00+\n\n[Events]\n\
         Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,note,plain\n",
    );
    let first = none.lines().next().unwrap().id;
    assert_eq!(template_preview_source(&none, Some(first), None), None);
}

// parity: TemplatePreview.TheSnapshotHoldsTheTemplatesAndTheSourceOnly
#[test]
fn the_snapshot_holds_the_templates_and_the_source_only() {
    let (doc, ids) = fixture();
    let texts = BTreeMap::from([(ids[1], b"{\\pos($x,$bottom)}".to_vec())]);
    let s = template_preview_snapshot(&doc, ids[7], &texts).unwrap();
    assert_eq!(s.info.len(), 2);
    assert_eq!(s.styles.len(), 2);
    assert_eq!(s.styles[1].fields[0], "Kanji");
    assert_eq!(s.dialogues.len(), 6);
    assert_eq!(s.dialogues[0].id, ids[0].0);
    assert_eq!(s.dialogues[1].id, ids[1].0);
    assert_eq!(s.dialogues[1].text, "{\\pos($x,$bottom)}");
    for i in [2, 3, 4] {
        assert_eq!(s.dialogues[i], template_placeholder());
        assert_eq!(s.dialogues[i].id, 0);
        assert!(s.dialogues[i].comment);
        assert!(s.dialogues[i].effect.is_empty());
        assert!(s.dialogues[i].text.is_empty());
    }
    assert_eq!(s.dialogues[5].id, ids[7].0);
    assert_eq!(s.selected, vec![10]);
    assert_eq!(s.active, 10);
    assert_eq!(template_preview_line_of(&s, 2), Some(ids[1]));
    assert_eq!(template_preview_line_of(&s, 3), None);
    assert_eq!(template_preview_line_of(&s, 6), Some(ids[7]));
    assert_eq!(template_preview_line_of(&s, 7), None);
    assert_eq!(template_preview_line_of(&s, 0), None);
    assert!(template_preview_snapshot(&doc, LineId(999_999), &BTreeMap::new()).is_none());
}

// parity: TemplatePreview.ATranslatedTemplatesTextStandsForItsTranslation
#[test]
fn a_translated_templates_text_stands_for_its_translation() {
    let (mut doc, ids) = fixture();
    edit_line(&mut doc, ids[1], |l| {
        l.translation = b"{\\pos(1,1)}".to_vec()
    });
    let texts = BTreeMap::from([(ids[1], b"{\\pos(2,2)}".to_vec())]);
    let s = template_preview_snapshot(&doc, ids[7], &texts).unwrap();
    assert_eq!(s.dialogues.len(), 6);
    assert_eq!(s.dialogues[1].text, "{\\pos(2,2)}");
    assert_eq!(s.dialogues[1].translation, "{\\pos($x,$y)}");
}

// parity: TemplatePreview.ATemplateThatIsAlsoAKaraokeLineIsBoth
#[test]
fn a_template_that_is_also_a_karaoke_line_is_both() {
    let (mut doc, ids) = fixture();
    edit_line(&mut doc, ids[9], |l| {
        l.effect = b"template line karaoke".to_vec()
    });
    assert!(template_kind_of(&line_at(&doc, 9)).is_some() && is_karaoke_line(&line_at(&doc, 9)));
    let texts = BTreeMap::from([(ids[9], b"{\\bord2}".to_vec())]);
    let s = template_preview_snapshot(&doc, ids[9], &texts).unwrap();
    let matches: Vec<_> = s.dialogues.iter().filter(|d| d.id == ids[9].0).collect();
    assert_eq!(matches.len(), 1);
    assert_eq!(matches[0].text, "{\\bord2}");

    let owners = template_owners_snapshot(&doc).unwrap();
    let idx = owners
        .dialogues
        .iter()
        .position(|d| d.id == ids[9].0)
        .unwrap();
    let script_idx = (idx + owners.info.len() + owners.styles.len()) as i32 + 1;
    assert!(owners.selected.contains(&script_idx));
}

// parity: TemplatePreview.AFilesGeneratedLinesGoToTheKaraokeLinesThatGiveThem
#[test]
fn a_files_generated_lines_go_to_the_karaoke_lines_that_give_them() {
    let file = load_doc(
        "[Script Info]\nScriptType: v4.00+\n\n[V4+ Styles]\n\
         Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n\
         Style: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n\n\
         [Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
         Comment: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,template line,{\\pos(1,1)}\n\
         Comment: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,karaoke,{\\k50}a\n\
         Comment: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,karaoke,{\\k50}a\n\
         Comment: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,karaoke,{\\k50}b\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,fx,{\\pos(1,1)}b\n\
         Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,fx,{\\pos(1,1)}a\n\
         Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,fx,{\\pos(1,1)}a\n",
    );
    let id: Vec<LineId> = file.lines().map(|l| l.id).collect();
    let s = template_owners_snapshot(&file).unwrap();
    assert_eq!(s.dialogues.len(), 4);
    assert_eq!(s.selected.len(), 3);
    let made = |from: LineId, start: i64, text: &str| MacroDialogueLine {
        generated_from: from.0,
        start_ms: start,
        end_ms: start + 1000,
        style: "Default".into(),
        effect: "fx".into(),
        text: text.into(),
        ..MacroDialogueLine::default()
    };
    let mut result = MacroResult {
        dialogues: s.dialogues,
        ..MacroResult::default()
    };
    result.dialogues.push(made(id[1], 0, "{\\pos(1,1)}a"));
    result.dialogues.push(made(id[2], 0, "{\\pos(1,1)}a"));
    result.dialogues.push(made(id[3], 1000, "{\\pos(1,1)}b"));
    assert_eq!(
        template_owners(&file, &result),
        BTreeMap::from([(id[4], id[3]), (id[5], id[1]), (id[6], id[2])])
    );
    result.dialogues.last_mut().unwrap().text = "{\\pos(2,2)}b".into();
    assert_eq!(
        template_owners(&file, &result),
        BTreeMap::from([(id[5], id[1]), (id[6], id[2])])
    );
    result.dialogues.push(made(id[1], 0, "{\\pos(3,3)}a"));
    assert!(template_owners(&file, &result).is_empty());
}

// parity: TemplatePreview.MarkedLinesLeaveTheUnmarkedToTheOtherKaraokeLines
#[test]
fn marked_lines_leave_the_unmarked_to_the_other_karaoke_lines() {
    let mut file = load_doc(
        "[Script Info]\nScriptType: v4.00+\n\n[V4+ Styles]\n\
         Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n\
         Style: Default,Arial,20,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n\n\
         [Events]\nFormat: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
         Comment: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,template line,{\\pos(1,1)}\n\
         Comment: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,karaoke,{\\k50}a\n\
         Comment: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,karaoke,{\\k50}b\n\
         Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,fx,{\\pos(1,1)}b\n\
         Dialogue: 0,0:00:00.00,0:00:01.00,Default,,0,0,0,fx,{\\pos(1,1)}a\n",
    );
    let id: Vec<LineId> = file.lines().map(|l| l.id).collect();
    edit_line(&mut file, id[3], |l| l.generated_from = id[2]);
    let made = |from: LineId, start: i64, text: &str| MacroDialogueLine {
        generated_from: from.0,
        start_ms: start,
        end_ms: start + 1000,
        style: "Default".into(),
        effect: "fx".into(),
        text: text.into(),
        ..MacroDialogueLine::default()
    };
    let result = MacroResult {
        dialogues: vec![
            made(id[1], 0, "{\\pos(1,1)}a"),
            made(id[2], 1000, "{\\pos(1,1)}b"),
        ],
        ..MacroResult::default()
    };
    assert_eq!(
        template_owners(&file, &result),
        BTreeMap::from([(id[4], id[1])])
    );
}

// parity: TemplatePreview.TheSnapshotKeepsTheSourcesPlaceAmongTheTemplates
#[test]
fn the_snapshot_keeps_the_sources_place_among_the_templates() {
    let (mut doc, ids) = fixture();
    assert!(doc.move_line(ids[1], None));
    let s = template_preview_snapshot(&doc, ids[7], &BTreeMap::new()).unwrap();
    assert_eq!(s.dialogues.len(), 6);
    assert_eq!(s.dialogues[4].id, ids[7].0);
    assert_eq!(s.dialogues[5].id, ids[1].0);
    assert_eq!(s.selected, vec![9]);
}

// parity: TemplatePreview.ThePreviewIsWhatTheRunGeneratedFromTheSource
#[test]
fn the_preview_is_what_the_run_generated_from_the_source() {
    let (_, ids) = fixture();
    let kept = MacroDialogueLine {
        id: ids[7].0,
        ..MacroDialogueLine::default()
    };
    let own = MacroDialogueLine {
        generated_from: ids[7].0,
        effect: "fx".into(),
        layer: 2,
        start_ms: 4000,
        end_ms: 4500,
        style: "Romaji".into(),
        text: "{\\pos(5,6)}ka".into(),
        ..MacroDialogueLine::default()
    };
    let mut own2 = own.clone();
    own2.text = "{\\pos(7,6)}ze".into();
    let other = MacroDialogueLine {
        generated_from: ids[4].0,
        text: "other".into(),
        ..MacroDialogueLine::default()
    };
    let result = MacroResult {
        dialogues: vec![kept, own, other, own2],
        ..MacroResult::default()
    };
    let lines = template_preview_lines(&result, ids[7]);
    assert_eq!(lines.len(), 2);
    assert_eq!(lines[0].text, b"{\\pos(5,6)}ka");
    assert_eq!(lines[1].text, b"{\\pos(7,6)}ze");
    assert_eq!(lines[0].effect, b"fx");
    assert_eq!(lines[0].layer.value, 2);
    assert_eq!(lines[0].start.value.microseconds(), 4_000_000);
    assert_eq!(lines[0].end.value.microseconds(), 4_500_000);
    assert_eq!(lines[0].generated_from, ids[7]);
    assert!(!lines[0].comment);
}

// parity: TemplatePreview.TheVideoDrawsThePreviewInPlaceOfTheSourcesLines
#[test]
fn the_video_draws_the_preview_in_place_of_the_sources_lines() {
    let (doc, ids) = fixture();
    let a = Line {
        text: b"{\\pos(9,9)}ha".to_vec(),
        start: TimeField {
            lexeme: b"0:00:01.00".to_vec(),
            value: DocumentTime::from_microseconds(1_000_000),
        },
        end: TimeField {
            lexeme: b"0:00:02.00".to_vec(),
            value: DocumentTime::from_microseconds(2_000_000),
        },
        ..Line::default()
    };
    let b = Line {
        text: b"{\\pos(9,9)}ru".to_vec(),
        start: TimeField {
            lexeme: b"0:00:02.00".to_vec(),
            value: DocumentTime::from_microseconds(2_000_000),
        },
        end: TimeField {
            lexeme: b"0:00:03.00".to_vec(),
            value: DocumentTime::from_microseconds(3_000_000),
        },
        ..Line::default()
    };
    let empty_set = BTreeSet::new();
    let empty_map = BTreeMap::new();
    let out = template_preview_document(
        &doc,
        ids[4],
        &[a.clone(), b.clone()],
        &empty_set,
        TemplatePreviewWindow {
            from_ms: 1000,
            to_ms: 3000,
        },
        &empty_map,
        &[],
    );
    assert_eq!(texts_of(&out), vec!["{\\pos(9,9)}ha", "{\\pos(9,9)}ru"]);

    let frame = template_preview_document(
        &doc,
        ids[4],
        &[a.clone(), b.clone()],
        &empty_set,
        TemplatePreviewWindow {
            from_ms: 2500,
            to_ms: 2500,
        },
        &empty_map,
        &[],
    );
    assert_eq!(texts_of(&frame), vec!["{\\pos(9,9)}ru"]);

    let later = template_preview_document(
        &doc,
        ids[4],
        &[a, b],
        &empty_set,
        TemplatePreviewWindow {
            from_ms: 5000,
            to_ms: 5000,
        },
        &empty_map,
        &[],
    );
    assert_eq!(
        texts_of(&later),
        vec!["{\\k50}ka{\\k50}ze", "{\\pos(1,2)}ka"]
    );
    assert_eq!(doc.lines().count(), 11);
}

// parity: TemplatePreview.AMarkedLineNoLongerFxStays
#[test]
fn a_marked_line_no_longer_fx_stays() {
    let (mut doc, ids) = fixture();
    edit_line(&mut doc, ids[6], |l| l.effect = b"note".to_vec());
    let mut a = line_at(&doc, 5);
    a.text = b"{\\pos(9,9)}ha".to_vec();
    let out = template_preview_document(
        &doc,
        ids[4],
        &[a],
        &BTreeSet::new(),
        TemplatePreviewWindow {
            from_ms: 1000,
            to_ms: 3000,
        },
        &BTreeMap::new(),
        &[],
    );
    assert_eq!(texts_of(&out), vec!["{\\pos(9,9)}ha", "{\\pos(3,2)}ru"]);
}

// parity: TemplatePreview.TheVideoTakesTheStylesTheRunMade
#[test]
fn the_video_takes_the_styles_the_run_made() {
    let (doc, ids) = fixture();
    let snapshot = macro_snapshot_of(&doc, &Selection::default());
    let mut r = MacroResult {
        styles: snapshot.styles.clone(),
        ..MacroResult::default()
    };
    assert_eq!(r.styles.len(), 2);
    r.styles[1].fields[2] = "40".into();
    let mut furigana = r.styles[0].clone();
    furigana.fields[0] = "Romaji-furigana".into();
    r.styles.push(furigana);

    let styles = template_preview_styles(&snapshot, &r);
    assert_eq!(styles.len(), 2);
    let out = template_preview_document(
        &doc,
        ids[4],
        &[line_at(&doc, 5)],
        &BTreeSet::new(),
        TemplatePreviewWindow {
            from_ms: 1000,
            to_ms: 3000,
        },
        &BTreeMap::new(),
        &styles,
    );
    let mut names = Vec::new();
    let mut sizes = Vec::new();
    for section in &out.parts().sections {
        for record in section.records.iter() {
            if let Record::Style(st) = record {
                names.push(String::from_utf8_lossy(&st.name).into_owned());
                sizes.push(String::from_utf8_lossy(&st.fields[2]).into_owned());
            }
        }
    }
    assert_eq!(names, vec!["Romaji", "Kanji", "Romaji-furigana"]);
    assert_eq!(sizes[1], "40");

    let before: usize = doc
        .parts()
        .sections
        .iter()
        .flat_map(|s| s.records.iter())
        .filter(|r| matches!(r, Record::Style(_)))
        .count();
    assert_eq!(before, 2);
}

// parity: TemplatePreview.ThePreviewStandsWhereTheSourcesLinesStood
#[test]
fn the_preview_stands_where_the_sources_lines_stood() {
    let (doc, ids) = fixture();
    let mut a = line_at(&doc, 5);
    let mut b = line_at(&doc, 6);
    a.text = b"{\\pos(9,9)}ha".to_vec();
    b.text = b"{\\pos(9,9)}ru".to_vec();
    a.generated_from = LineId(0);
    b.generated_from = LineId(0);
    let in_place = vec![
        "{\\pos(9,9)}ha",
        "{\\pos(9,9)}ru",
        "{\\k50}ka{\\k50}ze",
        "{\\pos(1,2)}ka",
    ];
    let window = TemplatePreviewWindow {
        from_ms: 1000,
        to_ms: 5000,
    };
    assert_eq!(
        texts_of(&template_preview_document(
            &doc,
            ids[4],
            &[a.clone(), b.clone()],
            &BTreeSet::new(),
            window,
            &BTreeMap::new(),
            &[],
        )),
        in_place
    );
    let mut unmarked = doc;
    for idx in [5, 6] {
        edit_line(&mut unmarked, ids[idx], |l| l.generated_from = LineId(0));
    }
    assert_eq!(
        texts_of(&template_preview_document(
            &unmarked,
            ids[4],
            &[a, b],
            &BTreeSet::from([ids[5], ids[6]]),
            window,
            &BTreeMap::new(),
            &[],
        )),
        in_place
    );
}

// parity: TemplatePreview.ANewPreviewStandsBeforeLaterKaraokeLinesLines
#[test]
fn a_new_preview_stands_before_later_karaoke_lines_lines() {
    let (doc, ids) = fixture();
    let mut none = doc.clone();
    none.remove_lines_if(|l| l.id == ids[5] || l.id == ids[6]);
    let mut a = line_at(&doc, 5);
    let mut b = line_at(&doc, 6);
    a.text = b"{\\pos(9,9)}ha".to_vec();
    b.text = b"{\\pos(9,9)}ru".to_vec();
    let expected = vec![
        "{\\k50}ka{\\k50}ze",
        "{\\pos(9,9)}ha",
        "{\\pos(9,9)}ru",
        "{\\pos(1,2)}ka",
    ];
    let window = TemplatePreviewWindow {
        from_ms: 1000,
        to_ms: 5000,
    };
    assert_eq!(
        texts_of(&template_preview_document(
            &none,
            ids[4],
            &[a.clone(), b.clone()],
            &BTreeSet::new(),
            window,
            &BTreeMap::new(),
            &[],
        )),
        expected
    );
    edit_line(&mut none, ids[8], |l| l.generated_from = LineId(0));
    assert_eq!(
        texts_of(&template_preview_document(
            &none,
            ids[4],
            &[a, b],
            &BTreeSet::new(),
            window,
            &BTreeMap::from([(ids[8], ids[7])]),
            &[],
        )),
        expected
    );
}

// parity: TemplatePreview.TheSourceIsLeftOutWhenItsTemplatesMakeLines
#[test]
fn the_source_is_left_out_when_its_templates_make_lines() {
    let (doc, ids) = fixture();
    let a = Line {
        text: b"{\\pos(9,9)}ka".to_vec(),
        start: TimeField {
            lexeme: b"0:00:04.00".to_vec(),
            value: DocumentTime::from_microseconds(4_000_000),
        },
        end: TimeField {
            lexeme: b"0:00:05.00".to_vec(),
            value: DocumentTime::from_microseconds(5_000_000),
        },
        ..Line::default()
    };
    let window = TemplatePreviewWindow {
        from_ms: 4500,
        to_ms: 4500,
    };
    let out = template_preview_document(
        &doc,
        ids[7],
        &[a],
        &BTreeSet::new(),
        window,
        &BTreeMap::new(),
        &[],
    );
    assert_eq!(texts_of(&out), vec!["{\\pos(9,9)}ka"]);
    let none = template_preview_document(
        &doc,
        ids[7],
        &[],
        &BTreeSet::new(),
        window,
        &BTreeMap::new(),
        &[],
    );
    assert_eq!(texts_of(&none), vec!["{\\k50}ka{\\k50}ze"]);
}

// parity: TemplatePreview.UnmarkedLinesFoundToBeTheSourcesAreLeftOutToo
#[test]
fn unmarked_lines_found_to_be_the_sources_are_left_out_too() {
    let (mut doc, ids) = fixture();
    edit_line(&mut doc, ids[5], |l| l.generated_from = LineId(0));
    edit_line(&mut doc, ids[6], |l| l.generated_from = LineId(0));
    let window = TemplatePreviewWindow {
        from_ms: 1500,
        to_ms: 1500,
    };
    let kept = template_preview_document(
        &doc,
        ids[4],
        &[],
        &BTreeSet::new(),
        window,
        &BTreeMap::new(),
        &[],
    );
    assert_eq!(kept.lines().count(), 2);
    let out = template_preview_document(
        &doc,
        ids[4],
        &[],
        &BTreeSet::from([ids[5], ids[6]]),
        window,
        &BTreeMap::new(),
        &[],
    );
    assert_eq!(out.lines().count(), 0);
}

// parity: TemplatePreview.PlayingTheLineKeepsOneTrack
#[test]
fn playing_the_line_keeps_one_track() {
    let ends = [500, 3000, 4000, 6000, 8000];
    let paused = template_preview_window(1500, false, 1000, 3000, &ends);
    assert_eq!(
        paused,
        TemplatePreviewWindow {
            from_ms: 1500,
            to_ms: 1500
        }
    );
    let looping = template_preview_window(2200, true, 1000, 3000, &ends);
    assert_eq!(
        looping,
        TemplatePreviewWindow {
            from_ms: 1000,
            to_ms: 3000
        }
    );
    let elsewhere = template_preview_window(5000, true, 1000, 3000, &ends);
    assert_eq!(
        elsewhere,
        TemplatePreviewWindow {
            from_ms: 4000,
            to_ms: i64::MAX
        }
    );
    let later = template_preview_window(5958, true, 1000, 3000, &ends);
    assert_eq!(later.from_ms, elsewhere.from_ms);
    assert_eq!(
        template_preview_window(6001, true, 1000, 3000, &ends).from_ms,
        6000
    );
    assert_eq!(
        template_preview_window(200, true, 1000, 3000, &ends).from_ms,
        i64::MIN
    );
}

// parity: TemplatePreview.PreviewRunsOnlyReadFromTheHost
#[test]
fn preview_runs_only_read_from_the_host() {
    for service in [
        HostService::TextExtents,
        HostService::FrameFromMs,
        HostService::MsFromFrame,
        HostService::VideoSize,
        HostService::Keyframes,
        HostService::ProjectProperties,
        HostService::AudioSelection,
        HostService::DecodePath,
        HostService::FileName,
        HostService::Gettext,
        HostService::FrameTimes,
        HostService::TextExtentsMany,
        HostService::TextOutline,
    ] {
        assert!(is_preview_service(service), "{service:?}");
    }
    for service in [
        HostService::ClipboardGet,
        HostService::ClipboardSet,
        HostService::OpenFiles,
        HostService::SaveFile,
        HostService::StatusText,
        HostService::EditorCursor,
        HostService::SetEditorCursor,
        HostService::EditorSelection,
        HostService::SetEditorSelection,
        HostService::EditorModified,
        HostService::Frame,
        HostService::FrequencyPeaks,
        HostService::ScriptResolution,
        HostService::FrameSize,
        HostService::FramePixel,
    ] {
        assert!(!is_preview_service(service), "{service:?}");
    }
}
