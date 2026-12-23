use crate::{MemoryIncludes, encode, line_of, open};
use hikari_document::{Command, DocumentSession, SubtitleDocument};
use hikari_hss::{
    ChangeBlock, GeneratedAssLine, GeneratedOrigin, HssBlock, HssId, KaraokeSyllable, MadePlace,
    SourceTimes, lay_changes,
};
use hikari_hss_session::{
    BlockLines, GeneratedView, HssBinding, MadeLines, SourceState, bake, change_generated_line,
    edit_karaoke, editable_line, remove_changes, remove_generated_line,
};
use hikari_subtitle::LineId;
use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

const FILE: &str = "HikariSub Source 1
seed: q4m7d2xa

[style Default]
font: 48 Arial

[style Hebrew]
font: 48 Arial
direction: rtl

[karaoke r6m2q4za] 5 7
style: Hebrew
~ 0 ki
~ 50 ra
~ 90 ra

[template t4m7k2qa]
class: syl
style: Hebrew
body:
  {\\an5}
";

/// One Line for each syllable, as the template makes them now, with the file's changes laid over them.
fn view(doc: &SubtitleDocument, tags: &str) -> GeneratedView {
    let source = line_of(doc, "r6m2q4za", 0);
    let binding = HssBinding::of(doc).unwrap();
    let karaoke = binding.karaoke_block(source.id).unwrap();
    let id = karaoke.id.clone();
    let block = HssId::parse("t4m7k2qa").unwrap();
    let place = |at: usize, text: &str| {
        let place = MadePlace::new(block.clone());
        Some(place.number("syl", at + 1).unit(text))
    };
    let syllables = karaoke.syllables.iter().enumerate();
    let made: Vec<GeneratedAssLine> = syllables
        .map(|(at, syllable)| GeneratedAssLine {
            comment: false,
            layer: 0,
            start: karaoke.start,
            end: karaoke.end,
            style: karaoke.style.clone(),
            actor: String::new(),
            margin_left: 0,
            margin_right: 0,
            margin_vertical: 0,
            effect: "fx".to_owned(),
            text: format!("{{{tags}}}{}", syllable.text),
            extradata: Vec::new(),
            place: place(at, &syllable.text),
        })
        .collect();
    let times = SourceTimes {
        start: karaoke.start,
        end: karaoke.end,
    };
    let laid = lay_changes(&made, times, binding.changes());
    let origins = laid.lines.iter().map(|line| GeneratedOrigin {
        made: line.made,
        change: line.change.clone(),
    });
    let made = MadeLines {
        calls: Arc::new(vec![BlockLines {
            block,
            lines: Some(made),
        }]),
        origins: origins.collect(),
        removed: laid.removed,
        read_with: Vec::new(),
    };
    let marked = laid.lines.into_iter().map(|laid| GeneratedAssLine {
        text: format!("\u{200f}{}", laid.line.text),
        ..laid.line
    });
    GeneratedView {
        lines: Arc::new([(id.clone(), marked.collect())].into()),
        sources: Arc::new([(id.clone(), SourceState::Ready)].into()),
        made: Arc::new([(id, Arc::new(made))].into()),
        ..GeneratedView::default()
    }
}

fn shown(doc: &SubtitleDocument, tags: &str) -> Vec<String> {
    let view = view(doc, tags);
    let lines = view.lines.values().flatten();
    lines
        .map(|line| line.text.trim_start_matches('\u{200f}').to_owned())
        .collect()
}

fn session() -> DocumentSession {
    let document = open(FILE, &MemoryIncludes(HashMap::new()));
    DocumentSession::new(document, false)
}

fn saved(session: &DocumentSession) -> String {
    String::from_utf8(encode(session.document()).unwrap().bytes).unwrap()
}

fn source(session: &DocumentSession) -> LineId {
    line_of(session.document(), "r6m2q4za", 0).id
}

fn run(session: &mut DocumentSession, edit: impl FnOnce(&mut SubtitleDocument)) {
    let revision = session.revision();
    let edit = |doc: &mut SubtitleDocument| {
        edit(doc);
        true
    };
    session
        .run(Command::new("Edit", revision, BTreeSet::new(), true, edit))
        .unwrap();
}

fn change(session: &mut DocumentSession, index: usize, edit: impl FnOnce(&mut GeneratedAssLine)) {
    let source = source(session);
    run(session, |doc| {
        let view = view(doc, "\\an5");
        let before = editable_line(doc, &view, source, index).unwrap();
        assert!(!before.line.text.starts_with('\u{200f}'));
        assert!(change_generated_line(doc, &view, source, index, edit).unwrap());
    });
}

fn changes(session: &DocumentSession) -> Vec<ChangeBlock> {
    let binding = HssBinding::of(session.document()).unwrap();
    binding.changes().cloned().collect()
}

#[test]
fn one_line_changes_keeps_its_block_and_goes_back_on_undo() {
    let mut session = session();
    let opened = saved(&session);
    change(&mut session, 1, |line| {
        line.text = "\u{200f}{\\an5\\blur3}ra".to_owned();
    });
    let first = saved(&session);
    assert!(
        first.contains("at: syl 2\nunit: ra\nwas-text: {\\an5}ra\n> {\\an5\\blur3}ra\n"),
        "{first}"
    );
    assert_eq!(
        shown(session.document(), "\\an7"),
        ["{\\an7}ki", "{\\an7\\blur3}ra", "{\\an7}ra"]
    );

    change(&mut session, 1, |line| line.layer = 4);
    let both = changes(&session);
    assert_eq!(both.len(), 1, "a Line has one change");
    assert!(both[0].change.text.is_some() && both[0].change.layer.is_some());

    let reopened = open(&saved(&session), &MemoryIncludes(HashMap::new()));
    assert_eq!(
        shown(&reopened, "\\an5"),
        shown(session.document(), "\\an5")
    );

    change(&mut session, 1, |line| {
        line.layer = 0;
        line.text = "{\\an5}ra".to_owned();
    });
    assert_eq!(saved(&session), opened, "as made again");
    assert!(session.undo() && session.undo());
    assert_eq!(saved(&session), first);
    let id = changes(&session)[0].id.clone();
    run(&mut session, |doc| {
        assert_eq!(remove_changes(doc, &[id]).unwrap(), 1)
    });
    assert_eq!(saved(&session), opened);
}

#[test]
fn a_change_goes_with_its_syllable_through_edits_of_the_karaoke() {
    let mut session = session();
    change(&mut session, 2, |line| line.layer = 7);
    let source = source(&session);
    let layers = |session: &DocumentSession| -> Vec<i64> {
        let view = view(session.document(), "\\an5");
        view.lines
            .values()
            .flatten()
            .map(|line| line.layer)
            .collect()
    };
    let new = |karaoke: &[KaraokeSyllable]| KaraokeSyllable {
        text: "ra".to_owned(),
        ..karaoke[0].clone()
    };
    run(&mut session, |doc| {
        edit_karaoke(doc, source, |karaoke| {
            let first = new(&karaoke.syllables);
            karaoke.syllables.insert(0, first);
        })
        .unwrap();
    });
    assert_eq!(layers(&session), [0, 0, 0, 7]);
    run(&mut session, |doc| {
        edit_karaoke(doc, source, |karaoke| {
            karaoke.syllables[3].text = "ru".to_owned()
        })
        .unwrap();
    });
    assert_eq!(layers(&session), [0, 0, 0, 7]);
    assert!(saved(&session).contains("at: syl 4\nunit: ru\n"));

    run(&mut session, |doc| {
        edit_karaoke(doc, source, |karaoke| drop(karaoke.syllables.pop())).unwrap();
    });
    assert_eq!(layers(&session), [0, 0, 0]);
    let document = session.document();
    let view = view(document, "\\an5");
    let lost = HssBinding::of(document)
        .unwrap()
        .changes_without_line(&view);
    assert_eq!(lost.count(), 1, "it stays in the file and is told");
    assert!(session.undo());
    assert_eq!(layers(&session), [0, 0, 0, 7]);
}

#[test]
fn baking_takes_the_changes_that_show_and_leaves_the_others() {
    let mut session = session();
    change(&mut session, 0, |line| line.text = "by hand".to_owned());
    let source = source(&session);
    run(&mut session, |doc| {
        let view = view(doc, "\\an5");
        remove_generated_line(doc, &view, source, 1).unwrap();
    });
    let lost = |doc: &mut SubtitleDocument| {
        hikari_hss_session::edit_hss(doc, |hss| {
            let change = hss.blocks.iter().find_map(|block| match block {
                HssBlock::Change(change) => Some(change.clone()),
                _ => None,
            });
            let mut change = change.unwrap();
            change.id = HssId::parse("c4m7k2qa").unwrap();
            change.place.unit = Some("mo".to_owned());
            hss.blocks.push(HssBlock::Change(change));
            Ok::<(), ()>(())
        })
        .unwrap();
    };
    run(&mut session, lost);
    let before = shown(session.document(), "\\an5");
    assert_eq!(before, ["by hand", "{\\an5}ra"]);
    run(&mut session, |doc| {
        let view = view(doc, "\\an5");
        let baked = bake(doc, &view, &[source]).unwrap();
        let texts = baked.lines_of(source).iter().map(|line| {
            let line = doc.line(*line).unwrap();
            String::from_utf8_lossy(&line.text).into_owned()
        });
        assert_eq!(texts.collect::<Vec<_>>(), before);
    });
    let left: Vec<String> = changes(&session)
        .iter()
        .map(|it| it.id.to_string())
        .collect();
    assert_eq!(left, ["c4m7k2qa"]);
}
