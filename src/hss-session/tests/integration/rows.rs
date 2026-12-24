use crate::{MemoryIncludes, line_of, open};
use hikari_ass::load_ass;
use hikari_document::SubtitleDocument;
use hikari_grid_core::RowKind;
use hikari_hss::{GeneratedAssLine, HssId, LineStatus, TemplateClass};
use hikari_hss_session::{
    GeneratedLines, Generator, GridRowKind, HssBinding, HssRowKind, KaraokePart, LineDetails,
    LockReason, RowFacts, RowRef, infer_ass_rows,
};
use hikari_subtitle::{DocumentTime, SharedLine};
use std::collections::HashMap;

const EPISODE: &str = "HikariSub Source 1
seed: q4m7d2xa
include: songs/op.hss

[style Default]
font: 48 Arial

[group g4h2k7ma] Cold open

@k3m5x2qa 1 2
style: Default
group: g4h2k7ma
> Hello

@x2b6t7mq 3 4
style: Default
comment
> TODO

[karaoke r6m2q4za] 5 8
style: Default
~ 0 hi
~ 100 ka
kanji-style: Default
kanji:
  2 光
translation: Light

[template t5k2m7qa]
class: syl
style: Default
body:
  $syl
";

const OP: &str = "HikariSub Source 1

@b2b3c4d5 0 1
style: Default
> La la
";

fn generated(start: i64) -> GeneratedAssLine {
    GeneratedAssLine {
        comment: false,
        layer: 0,
        start: DocumentTime::from_microseconds(start),
        end: DocumentTime::from_microseconds(start + 500_000),
        style: "Default".to_owned(),
        actor: String::new(),
        margin_left: 0,
        margin_right: 0,
        margin_vertical: 0,
        effect: "fx".to_owned(),
        text: "hi".to_owned(),
        extradata: Vec::new(),
        place: None,
    }
}

fn summary(rows: &[RowFacts]) -> Vec<(HssRowKind, Option<LockReason>, Option<&str>, usize)> {
    rows.iter()
        .map(|r| (r.kind, r.lock, r.include.as_deref(), r.depth))
        .collect()
}

#[test]
fn row_kinds_cover_every_hss_and_inferred_ass_row() {
    let includes = MemoryIncludes(HashMap::from([("songs/op.hss", OP)]));
    let doc = open(EPISODE, &includes);
    let binding = HssBinding::of(&doc).unwrap();
    let karaoke = HssId::parse("r6m2q4za").unwrap();
    let output: GeneratedLines =
        [(karaoke, vec![generated(5_000_000), generated(6_000_000)])].into();
    let rows = binding.rows(&doc, Some(&output));

    use HssRowKind as K;
    use LockReason as L;
    assert_eq!(
        summary(&rows),
        [
            (K::IncludedLine, Some(L::Included), Some("songs/op.hss"), 0),
            (K::GroupHeader, None, None, 0),
            (K::Line, None, None, 1),
            (K::CommentLine, None, None, 0),
            (K::KaraokeBlock, Some(L::Karaoke), None, 0),
            (
                K::KaraokePart(KaraokePart::Kanji),
                Some(L::KaraokePart),
                None,
                0
            ),
            (
                K::KaraokePart(KaraokePart::Translation),
                Some(L::KaraokePart),
                None,
                0
            ),
            (K::GeneratedRun, Some(L::Generated), None, 0),
            (K::GeneratedLine, Some(L::Generated), None, 1),
            (K::GeneratedLine, Some(L::Generated), None, 1),
        ]
    );
    assert_eq!(rows[1].row, RowRef::Line(line_of(&doc, "g4h2k7ma", 0).id));
    let run = rows[7].run.as_ref().unwrap();
    let places = binding.run_places(&doc, output.keys());
    let place = &places[0];
    assert_eq!(
        (RowRef::Line(place.source), RowRef::Line(place.last)),
        (rows[4].row.clone(), rows[6].row.clone())
    );
    assert_eq!(place.generators, run.generators);
    assert_eq!(
        run.generators,
        [Generator::Template {
            class: TemplateClass::Syl,
            style: "Default".to_owned()
        }]
    );
    assert_eq!(
        (run.count, run.start, run.end),
        (
            2,
            DocumentTime::from_microseconds(5_000_000),
            DocumentTime::from_microseconds(6_500_000)
        )
    );

    let ass = b"[Script Info]\nScriptType: v4.00+\n\n[Events]\n\
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
Comment: 0,0:00:00.00,0:00:00.00,Default,,0,0,0,template syl,{\\fad(100,100)}\n\
Dialogue: 0,0:00:00.00,0:00:01.00,Default,[tree_description],0,0,0,,Cold open\n\
Dialogue: 0,0:00:00.00,0:00:01.00,Default,[tree_opened],0,0,0,,In the group\n\
Comment: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,karaoke,{\\k50}ka{\\k50}ra\n\
Dialogue: 0,0:00:01.00,0:00:01.50,Default,,0,0,0,fx,{\\fad(100,100)}ka\n\
Comment: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,A note\n\
Dialogue: 0,0:00:05.00,0:00:06.00,Default,,0,0,0,,Plain\n\
Dialogue: 0,0:00:06.00,0:00:07.00,Default,,0,0,0,,{\\k20}la{\\k30}la\n";
    let ass_doc = SubtitleDocument::new(load_ass(ass).document);
    assert_eq!(
        summary(&infer_ass_rows(&ass_doc)),
        [
            (K::GroupHeader, None, None, 0),
            (K::Line, None, None, 1),
            (K::KaraokeBlock, None, None, 0),
            (K::GeneratedLine, Some(L::Generated), None, 0),
            (K::CommentLine, None, None, 0),
            (K::Line, None, None, 0),
            (K::KaraokeBlock, None, None, 0),
        ]
    );

    let grid = |kind: RowKind, is_part: bool| GridRowKind { kind, is_part };
    for (kind, expected) in [
        (K::Line, grid(RowKind::Dialogue, false)),
        (K::CommentLine, grid(RowKind::Comment, false)),
        (K::KaraokeBlock, grid(RowKind::KaraokeBlock, false)),
        (
            K::KaraokePart(KaraokePart::Kanji),
            grid(RowKind::KaraokeBlock, true),
        ),
        (K::GroupHeader, grid(RowKind::GroupHeader, false)),
        (K::GeneratedRun, grid(RowKind::FoldedRun, false)),
        (K::GeneratedLine, grid(RowKind::GeneratedLine, false)),
        (K::IncludedLine, grid(RowKind::IncludedLine, false)),
    ] {
        assert_eq!(kind.to_grid_row_kind(), expected, "{kind:?}");
    }
}

#[test]
fn the_generators_of_an_included_file_make_lines_of_the_open_one() {
    let (episode, template) = EPISODE.split_at(EPISODE.find("[template").unwrap());
    let motion = "[motion m2k7d4qa]\nsource: b2b3c4d5\ntrack:\n  1 2 100 100 0\n";
    let graph = "[graph h3m6k2qa] Classic fill\nstyle: Default\nbody:\n  {}\n";
    let op = format!("{OP}\n{motion}\n{template}\n{graph}");
    let includes = MemoryIncludes(HashMap::from([("songs/op.hss", &*op.leak())]));
    let doc = open(episode, &includes);
    let binding = HssBinding::of(&doc).unwrap();
    assert!(binding.makes_lines());
    let id = |id| HssId::parse(id).unwrap();
    let output: GeneratedLines = [
        (id("b2b3c4d5"), vec![generated(1_000_000)]),
        (id("r6m2q4za"), vec![generated(5_000_000)]),
    ]
    .into();
    let rows = binding.rows(&doc, Some(&output));
    let made_by: Vec<_> = rows
        .into_iter()
        .filter_map(|row| Some(row.run?.generators))
        .collect();
    let template = Generator::Template {
        class: TemplateClass::Syl,
        style: "Default".to_owned(),
    };
    let graph = Generator::Graph {
        name: "Classic fill".to_owned(),
    };
    assert_eq!(
        made_by,
        [vec![Generator::Motion { frames: 1 }], vec![template, graph]]
    );
}

#[test]
fn a_line_added_since_the_file_was_opened_shows_its_generated_lines() {
    let graph = "[graph h3m6k2qa] Glow\nbody:\n  {\"target\": \"lines\", \"sources\": [{\"text\": \"New\"}]}\n";
    let includes = MemoryIncludes(HashMap::from([("songs/op.hss", OP)]));
    let mut doc = open(&format!("{EPISODE}\n{graph}"), &includes);
    let hello = line_of(&doc, "k3m5x2qa", 0);
    let mut added = hello.clone();
    added.text = b"New".to_vec();
    let added = doc.insert_line_after(hello.id, &SharedLine::new(added));
    let added = added.expect("it goes in");
    let binding = HssBinding::of(&doc).unwrap();
    let id = binding.id_for(added).unwrap();
    let output: GeneratedLines = [(id, vec![generated(1_000_000)])].into();

    let rows = binding.rows(&doc, Some(&output));
    let run = rows
        .iter()
        .find_map(|row| Some((&row.row, row.run.as_ref()?)));
    let (row, run) = run.expect("the new Line has a run");
    let glow = [Generator::Graph {
        name: "Glow".to_owned(),
    }];
    assert_eq!(*row, RowRef::GeneratedRun { source: added });
    assert_eq!(run.generators, glow);
    let places = binding.run_places(&doc, output.keys());
    assert_eq!(
        (places[0].source, &places[0].generators[..]),
        (added, &glow[..])
    );
}

#[test]
fn line_details_cover_own_and_included_lines() {
    let op = OP.replace("> La la", "speaker: Choir\nsound\n> La la");
    let episode = EPISODE.replace("> Hello", "status: edited\nforced\n> Hello");
    let includes = MemoryIncludes(HashMap::from([("songs/op.hss", &*op.leak())]));
    let doc = open(&episode, &includes);
    let binding = HssBinding::of(&doc).unwrap();
    let included = LineDetails {
        speaker: Some("Choir".to_owned()),
        sound: true,
        ..LineDetails::default()
    };
    let own = LineDetails {
        status: Some(LineStatus::Edited),
        forced: true,
        ..LineDetails::default()
    };
    assert_eq!(
        binding.line_details(&doc),
        HashMap::from([
            (line_of(&doc, "b2b3c4d5", 0).id, included),
            (line_of(&doc, "k3m5x2qa", 0).id, own),
        ])
    );
}
