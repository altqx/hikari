use hikari_ass::load_ass;
use hikari_automation::*;
use hikari_document::SubtitleDocument;
use hikari_lua_protocol::{MacroDialogueLine, MacroResult};
use hikari_subtitle::{Line, LineId, SharedLine};
use std::collections::BTreeMap;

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
