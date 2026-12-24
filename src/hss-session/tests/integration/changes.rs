use crate::{MemoryIncludes, encode, line_of, open};
use hikari_document::{Command, DocumentSession, DraftChange, SubtitleDocument};
use hikari_grid_core::{
    JoinKind, LegacyTimebase, SplitTimes, delete_lines, duplicate_lines, join_lines,
    split_at_cursor,
};
use hikari_hss::{
    ChangeBlock, GeneratedAssLine, GeneratedOrigin, HssBlock, HssId, KaraokeSyllable, MadePlace,
    SourceTimes, lay_changes,
};
use hikari_hss_session::{
    BlockLines, GeneratedView, HssBinding, MadeLines, SourceState, bake, change_generated_line,
    edit_karaoke, editable_line, remove_changes, remove_effects, remove_generated_line,
};
use hikari_subtitle::{DocumentTime, LineId};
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
        place: None,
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
    let before = view(session.document(), "\\an5");
    run(&mut session, |doc| {
        edit_karaoke(doc, source, |karaoke| {
            let first = new(&karaoke.syllables);
            karaoke.syllables.insert(0, first);
        })
        .unwrap();
    });
    assert_eq!(layers(&session), [0, 0, 0, 7]);
    let now = view(session.document(), "\\an5");
    let id = HssId::parse("r6m2q4za").unwrap();
    let moved = [0, 1].map(|index| before.index_in(&now, &id, index));
    assert_eq!(moved, [Some(1), None], "one of two ra can't be told");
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

const SPLIT_FILE: &str = "HikariSub Source 1

[style Sign]
font: 48 Arial

@s2d4n2ce 0:01 0:05
style: Sign
> {\\b1}Hello wo

@s2d4n2cf 0:01 0:05
style: Sign
> other

[graph g2b3c4d5] Sparkles
style: Sign
body:
  {}

[effect e2b3c4d5] frames
source: s2d4n2ce
source: s2d4n2cf

[change c2aaaaaa]
source: s2d4n2ce
by: g2b3c4d5
at: char 7
unit: w
was-layer: 0
layer: 1

[change c2bbbbbb]
source: s2d4n2ce
by: e2b3c4d5
at: time 3
source-times: 0:01 0:05
was-layer: 0
layer: 2

[change c2cccccc]
source: s2d4n2ce
by: g2b3c4d5
was-layer: 0
layer: 3
";

/// Each change as its source, its place and its layer.
fn places(document: &SubtitleDocument) -> Vec<String> {
    let binding = HssBinding::of(document).expect("an .hss");
    let first = document
        .lines()
        .next()
        .and_then(|line| binding.hss_id(line.id));
    let place = |change: &ChangeBlock| {
        let parts = change.place.parts.iter().map(ToString::to_string);
        let parts: Vec<String> = parts.collect();
        let layer = change.change.layer.as_ref().expect("a layer").now;
        let line = if Some(&change.source) == first.as_ref() {
            "first"
        } else {
            "second"
        };
        format!("{layer} {line} {}", parts.join(" "))
            .trim_end()
            .to_owned()
    };
    let mut places: Vec<String> = binding.changes().map(place).collect();
    places.sort();
    places
}

fn select(session: &mut DocumentSession, lines: &[LineId]) {
    let mut selection = session.selection().clone();
    selection.active = lines.first().copied();
    selection.selected = lines.iter().copied().collect();
    session.set_selection(selection);
}

fn left_out(session: &DocumentSession) -> Option<usize> {
    let left_out = HssBinding::of(session.document()).and_then(HssBinding::left_out);
    left_out.map(|left_out| left_out.changes)
}

#[test]
fn changes_go_with_the_part_of_the_line_they_are_for() {
    let start = || {
        let document = open(SPLIT_FILE, &MemoryIncludes(HashMap::new()));
        let mut session = DocumentSession::new(document, false);
        let line = line_of(session.document(), "s2d4n2ce", 0).id;
        select(&mut session, &[line]);
        (session, line)
    };
    let all = ["1 first char 7", "2 first time 3", "3 first"];
    let (mut session, line) = start();
    assert_eq!(places(session.document()), all);

    duplicate_lines(&mut session, None, false).unwrap();
    let mut twice = [all, ["1 second char 7", "2 second time 3", "3 second"]].concat();
    twice.sort_unstable();
    assert_eq!(places(session.document()), twice);
    let rows: Vec<LineId> = session.document().lines().map(|line| line.id).collect();
    select(&mut session, &rows[..2]);
    join_lines(&mut session, JoinKind::Join, None).unwrap();
    let with_the_same_times = [&["1 first char 17"], &all[..]].concat();
    assert_eq!(places(session.document()), with_the_same_times);
    assert_eq!(left_out(&session), Some(2));
    assert!(session.undo() && session.undo());
    assert_eq!(saved(&session), SPLIT_FILE);

    let timebase = LegacyTimebase::default();
    split_at_cursor(&mut session, line, 11, SplitTimes::Estimate, &timebase, 0).unwrap();
    assert_eq!(
        places(session.document()),
        [
            "1 second char 1",
            "2 second time 0.14",
            "3 first",
            "3 second"
        ]
    );
    let rows: Vec<LineId> = session.document().lines().map(|line| line.id).collect();
    select(&mut session, &rows[..2]);
    join_lines(&mut session, JoinKind::Join, None).unwrap();
    let after_a_space = ["1 first char 8", "2 first time 3", "3 first"];
    assert_eq!(places(session.document()), after_a_space);
    assert_eq!(left_out(&session), Some(1));

    let (mut session, _) = start();
    delete_lines(&mut session).unwrap();
    assert_eq!(places(session.document()), [""; 0]);
    assert_eq!(left_out(&session), None);

    let (mut session, line) = start();
    run(&mut session, |doc| {
        remove_effects(doc, &[line]).unwrap();
    });
    assert_eq!(places(session.document()), ["1 first char 7", "3 first"]);
    assert_eq!(left_out(&session), Some(1));
}

#[test]
fn changes_stay_on_their_lines_through_the_line_editor() {
    let document = open(SPLIT_FILE, &MemoryIncludes(HashMap::new()));
    let mut session = DocumentSession::new(document, false);
    let rows: Vec<LineId> = session.document().lines().map(|line| line.id).collect();
    let line = rows[0];
    session.edit_draft_text(line, b"wow {\\b1}Hello wo".to_vec());
    assert!(session.commit_draft());
    let typed_before = ["1 first char 11", "2 first time 3", "3 first"];
    assert_eq!(places(session.document()), typed_before);

    let at = |seconds: i64| DocumentTime::from_microseconds(seconds * 1_000_000);
    let start = DraftChange {
        start: Some(at(2)),
        ..DraftChange::default()
    };
    session.edit_draft(line, &start);
    assert!(session.commit_draft());
    select(&mut session, &rows);
    let end = DraftChange {
        end: Some(at(9)),
        ..DraftChange::default()
    };
    session.edit_draft(line, &end);
    assert!(session.commit_draft_to_selected("End", true, None, None));
    let same_moment = ["1 first char 11", "2 first time 2", "3 first"];
    assert_eq!(places(session.document()), same_moment);
    assert!(saved(&session).contains("source-times: 2 9\n"));
    assert!(session.undo() && session.undo());
    assert_eq!(places(session.document()), typed_before);
}

const TWO_KARAOKE: &str = "
[karaoke r6m2q4zb] 7 9
style: Hebrew
~ 0 mo
~ 50 no

[change c2aaaaaa]
source: r6m2q4za
by: t4m7k2qa
at: syl 2
unit: ra
was-layer: 0
layer: 1

[change c2bbbbbb]
source: r6m2q4zb
by: t4m7k2qa
at: syl 2
unit: no
was-layer: 0
layer: 2

[effect e2b3c4d5] frames
source: r6m2q4za
source: r6m2q4zb
";

#[test]
fn changes_go_with_the_karaoke_line_that_is_deleted_or_joined() {
    let start = || {
        let file = format!("{FILE}{TWO_KARAOKE}");
        let document = open(&file, &MemoryIncludes(HashMap::new()));
        let session = DocumentSession::new(document, false);
        let rows: Vec<LineId> = session.document().lines().map(|line| line.id).collect();
        assert_eq!(
            places(session.document()),
            ["1 first syl 2", "2 second syl 2"]
        );
        (session, rows)
    };
    let (mut session, rows) = start();
    select(&mut session, &rows[1..]);
    delete_lines(&mut session).unwrap();
    assert_eq!(places(session.document()), ["1 first syl 2"]);
    assert!(!saved(&session).contains("r6m2q4zb"));

    let (mut session, rows) = start();
    select(&mut session, &rows);
    join_lines(&mut session, JoinKind::Join, None).unwrap();
    assert_eq!(
        places(session.document()),
        ["1 first syl 2", "2 first syl 5"]
    );
    assert_eq!(left_out(&session), None);
}

#[test]
fn changes_go_with_the_syllables_of_a_karaoke_line_in_two() {
    let mut session = session();
    for (index, layer) in [(0, 1), (2, 3)] {
        change(&mut session, index, |line| line.layer = layer);
    }
    let line = source(&session);
    select(&mut session, &[line]);
    let timebase = LegacyTimebase::default();
    let after_first = "{\\k50}ki{\\k40}".len();
    let times = SplitTimes::Keep;
    split_at_cursor(&mut session, line, after_first, times, &timebase, 0).unwrap();
    assert_eq!(
        places(session.document()),
        ["1 first syl 1", "3 second syl 2"]
    );
}
