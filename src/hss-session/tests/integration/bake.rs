use crate::{MemoryIncludes, encode, line_of, open};
use hikari_document::{Command, DocumentSession, SubtitleDocument};
use hikari_hss::{
    CompileError, CompileOptions, CompiledAssReadBack, EffectBlock, GeneratedAssLine,
    GeneratorContext, GeneratorProvider, GraphBlock, HssBlock, HssId, KanjiGroup, KaraokeBlock,
    MotionBlock, TemplateBlock, compile_to_ass, parse_hss, verify_compiled_ass,
};
use hikari_hss_session::{
    GeneratedEditError, GeneratedView, HssBinding, SourceState, bake, bake_all, edit_hss,
    edit_karaoke, remove_effects, reroll, reroll_all,
};
use hikari_subtitle::{Line, LineId, Record, StyleRecord};
use std::collections::{BTreeSet, HashMap};
use std::sync::Arc;

const SOURCE: &str = "HikariSub Source 1
seed: q4m7d2xa
include: op.hss

[style Default]
font: 48 Arial

[style Graphed]
font: 48 Arial

[style Hebrew]
font: 48 Arial
direction: rtl

[group g2k5m7qa] Signs

@k3m5x2qa 1 2
style: Default
group: g2k5m7qa
> Two sources

@k3m5x2qb 3 4
style: Hebrew
speaker: Sign
forced
> The other one

@k3m5x2qc 5 6
style: Default
> Layers

@k3m5x2qd 7 8
style: Default
> Moves

@k3m5x2qe 7.5 8
style: Default
> Ordinary

[karaoke r6m2q4za] 9 12
style: Default
~ 0 hi
~ 100 ka
kanji-style: Default
kanji:
  2 光
translation-style: Hebrew
translation: Light

[karaoke r6m2q4zb] 13 16
style: Hebrew
~ 0 no

[karaoke r6m2q4zc] 17 18
style: Graphed
~ 0 mi
~ 50 zu
kanji-style: Hebrew
kanji-skip
kanji:
  2 水
translation-style: Graphed
translation: Water

[template t4m7k2qa]
class: syl
style: Default
body:
  {\\an5}

[graph h3m6k2qb] Bubbles
style: Graphed
body:
  {
    \"nodes\": []
  }

[graph h3m6k2qa] Sparkles
style: Default
body:
  {
    \"nodes\": []
  }

[effect e3m6k2qa] gradient
source: k3m5x2qa
source: k3m5x2qb

[effect e3m6k2qb] layers
source: k3m5x2qc

[effect e3m6k2qc] frames
source: k3m5x2qd

[motion m3m6k2qa]
source: k3m5x2qd
source: k3m5x2qe
track:
  0 0 100 100 0
";

const OP: &str = "HikariSub Source 1

[karaoke a6m2q4za] 0 1
style: Default
~ 0 op
";

/// Two Lines for each source, which tell the block, the seed and the source apart.
struct Two;

fn two(
    name: &str,
    source: &HssBlock,
    ctx: &GeneratorContext<'_>,
) -> Result<Option<Vec<GeneratedAssLine>>, CompileError> {
    let (id, start, end, style) = match source {
        HssBlock::Line(line) => (&line.id, line.start, line.end, &line.style),
        HssBlock::Karaoke(karaoke) => (&karaoke.id, karaoke.start, karaoke.end, &karaoke.style),
        _ => return Ok(None),
    };
    let line = |part: i64| GeneratedAssLine {
        comment: false,
        layer: part,
        start,
        end,
        style: style.clone(),
        actor: String::new(),
        margin_left: 0,
        margin_right: 0,
        margin_vertical: 0,
        effect: "fx".to_owned(),
        text: format!("{name} {id} {}\\N{part}", ctx.derived_seed),
        extradata: vec![("own".to_owned(), vec![b'x'])],
        place: None,
    };
    Ok(Some(vec![line(0), line(1)]))
}

impl GeneratorProvider for Two {
    fn run_templates(
        &self,
        templates: &[&TemplateBlock],
        karaoke: &KaraokeBlock,
        ctx: &GeneratorContext<'_>,
    ) -> Result<Option<Vec<GeneratedAssLine>>, CompileError> {
        if !templates[0].selects(&karaoke.style) {
            return Ok(Some(Vec::new()));
        }
        two("template", &HssBlock::Karaoke(karaoke.clone()), ctx)
    }

    fn run_graph(
        &self,
        graph: &GraphBlock,
        source: &HssBlock,
        ctx: &GeneratorContext<'_>,
    ) -> Result<Option<Vec<GeneratedAssLine>>, CompileError> {
        match source {
            HssBlock::Karaoke(_) => {
                let made = two("graph", source, ctx)?;
                Ok(made.map(|mut lines| {
                    for line in &mut lines {
                        line.effect = format!("fx {}", graph.name);
                    }
                    lines
                }))
            }
            _ => Ok(None),
        }
    }

    fn run_effect(
        &self,
        effect: &EffectBlock,
        source: &HssBlock,
        ctx: &GeneratorContext<'_>,
    ) -> Result<Option<Vec<GeneratedAssLine>>, CompileError> {
        two(effect.id.as_str(), source, ctx)
    }

    fn run_motion(
        &self,
        motion: &MotionBlock,
        source: &HssBlock,
        ctx: &GeneratorContext<'_>,
    ) -> Result<Option<Vec<GeneratedAssLine>>, CompileError> {
        two(motion.id.as_str(), source, ctx)
    }
}

fn includes() -> MemoryIncludes {
    MemoryIncludes(HashMap::from([("op.hss", OP)]))
}

fn text(bytes: &[u8]) -> String {
    String::from_utf8_lossy(bytes).into_owned()
}

/// The Lines that show, as the renderer gets them, and what each source made.
fn compiled(doc: &SubtitleDocument) -> (Vec<String>, GeneratedView) {
    let source = parse_hss(&encode(doc).unwrap().bytes).document;
    let options = CompileOptions {
        root_path: "ep.hss",
        ..CompileOptions::default()
    };
    let includes = includes();
    let out = compile_to_ass(&source, Some(&includes), &Two, &options).unwrap();
    let lines = out.document.lines().filter(|line| !line.comment);
    let row = |line: &Line| {
        let (start, end) = (line.start.value, line.end.value);
        let (style, text) = (text(&line.style), text(&line.text));
        format!("{} {start:?} {end:?} {style} {text}", line.layer.value)
    };
    let shown = lines.map(row).collect();
    let read =
        verify_compiled_ass(&source, Some(&includes), &out.ass_bytes, &Two, &options).unwrap();
    let CompiledAssReadBack::Valid { generated, .. } = read else {
        panic!("{read:?}");
    };
    (shown, GeneratedView::read_back(generated.lines))
}

fn saved(doc: &SubtitleDocument) -> String {
    String::from_utf8(encode(doc).unwrap().bytes).unwrap()
}

fn run(session: &mut DocumentSession, edit: impl FnOnce(&mut SubtitleDocument) -> bool) {
    let revision = session.revision();
    let command = Command::new("Edit", revision, BTreeSet::new(), true, edit);
    session.run(command).unwrap();
}

fn id_of(doc: &SubtitleDocument, id: &str) -> LineId {
    line_of(doc, id, 0).id
}

#[test]
fn baking_keeps_every_line_that_compiles_and_undo_brings_the_blocks_back() {
    let mut session = DocumentSession::new(open(SOURCE, &includes()), false);
    let opened = saved(session.document());
    let (before, made) = compiled(session.document());
    let effect = id_of(session.document(), "k3m5x2qb");

    run(&mut session, |doc| {
        let baked = bake(doc, &made, &[effect]).unwrap();
        assert_eq!(baked.line_count(), 4, "both sources of the block");
        let second = doc.line(baked.lines_of(effect)[1]).unwrap();
        assert!(second.text.ends_with(b"\\N1"));
        assert!(second.details.forced && *second.speaker() == *"Sign");
        true
    });
    assert_eq!(compiled(session.document()).0, before);

    let (_, made) = compiled(session.document());
    run(&mut session, |doc| {
        let baked = bake_all(doc, &made).unwrap();
        assert_eq!((baked.line_count(), baked.left), (2 + 2 + 2 + 4 + 2, 1));
        true
    });
    let baked = saved(session.document());
    let (after, left) = compiled(session.document());
    assert_eq!(after, before);
    let left: Vec<&str> = left.lines.keys().map(|id| id.as_str()).collect();
    assert_eq!(left, ["a6m2q4za"], "an included block stays generated");

    let reopened = open(&baked, &includes());
    assert_eq!(compiled(&reopened).0, before);
    assert_eq!(saved(&reopened), baked);

    assert!(session.undo() && session.undo());
    assert_eq!(saved(session.document()), opened);
}

#[test]
fn a_bake_keeps_what_was_typed_in_the_karaoke_before() {
    let mut doc = open(SOURCE, &includes());
    let karaoke = id_of(&doc, "r6m2q4za");
    let translate = |doc: &mut SubtitleDocument, to: &str| {
        edit_karaoke(doc, karaoke, |block| block.translation = Some(to.into())).unwrap();
    };
    translate(&mut doc, "Lamp");
    let (before, made) = compiled(&doc);
    bake(&mut doc, &made, &[karaoke]).unwrap();
    assert_eq!(compiled(&doc).0, before);
    let baked = saved(&doc);
    assert!(baked.contains("comment") && baked.contains("translation: Lamp"));
    translate(&mut doc, "Light");
    assert_eq!(
        saved(&doc),
        baked.replace("translation: Lamp", "translation: Light")
    );
}

#[test]
fn a_bake_that_would_lose_lines_is_refused() {
    let mut doc = open(SOURCE, &includes());
    let (_, mut made) = compiled(&doc);
    let opened = saved(&doc);
    let source = id_of(&doc, "k3m5x2qa");
    let included = id_of(&doc, "a6m2q4za");
    let ordinary = id_of(&doc, "r6m2q4zb");
    let other = HssBinding::of(&doc)
        .unwrap()
        .hss_id(id_of(&doc, "k3m5x2qb"))
        .unwrap();
    let making = SourceState::Making { expected: None };
    Arc::make_mut(&mut made.sources).insert(other.clone(), making);
    for (line, refusal) in [
        (included, GeneratedEditError::Included(included)),
        (ordinary, GeneratedEditError::NothingGenerated(ordinary)),
        (source, GeneratedEditError::NotMade(other)),
    ] {
        assert_eq!(bake(&mut doc, &made, &[line]), Err(refusal));
    }
    let old = made.outdated();
    let refused = bake(&mut doc, &old, &[source]);
    assert!(matches!(refused, Err(GeneratedEditError::NotMade(_))));
    let refused = bake_all(&mut doc, &old);
    assert!(matches!(refused, Err(GeneratedEditError::NotMade(_))));
    assert_eq!(saved(&doc), opened);
}

#[test]
fn reroll_and_remove_change_only_their_blocks() {
    let drawn = "\n@k3m5x2qf 19 20\nstyle: Graphed\n> Drawn\n";
    let mut doc = open(&format!("{SOURCE}{drawn}"), &includes());
    let (before, _) = compiled(&doc);
    let changed = |doc: &SubtitleDocument, before: &[String]| -> Vec<String> {
        let after = compiled(doc).0;
        assert_eq!(after.len(), before.len());
        let pairs = before.iter().zip(after).filter(|(a, b)| *a != b);
        pairs
            .map(|(line, _)| line.split(' ').nth(4).unwrap_or_default().to_owned())
            .collect()
    };
    let made_by_one = id_of(&doc, "k3m5x2qb");
    reroll(&mut doc, &[made_by_one]).unwrap();
    assert_eq!(changed(&doc, &before).len(), 4);
    let (before, _) = compiled(&doc);
    let gradient = id_of(&doc, "k3m5x2qa");
    reroll(&mut doc, &[gradient]).unwrap();
    assert_eq!(
        changed(&doc, &before).len(),
        4,
        "no graph runs on a Line with an effect"
    );

    let seeds = |doc: &SubtitleDocument| -> Vec<Option<HssId>> {
        let blocks = &HssBinding::of(doc).unwrap().hss().blocks;
        let graphs = blocks.iter().filter_map(|block| match block {
            HssBlock::Graph(graph) => Some(graph.seed.clone()),
            _ => None,
        });
        graphs.collect()
    };
    let (graphed, moving) = (id_of(&doc, "k3m5x2qf"), id_of(&doc, "k3m5x2qe"));
    assert_eq!(
        reroll(&mut doc, &[graphed, moving]),
        Err(GeneratedEditError::NothingGenerated(moving))
    );
    assert_eq!(seeds(&doc), [None, None]);
    reroll(&mut doc, &[graphed]).unwrap();
    assert!(matches!(seeds(&doc)[..], [Some(_), None]));

    let (before, _) = compiled(&doc);
    reroll_all(&mut doc).unwrap();
    let made = before.iter().filter(|line| line.contains("\\N"));
    assert_eq!(changed(&doc, &before).len(), made.count());

    assert_eq!(remove_effects(&mut doc, &[gradient]), Ok(1));
    let after = saved(&doc);
    assert!(!after.contains("gradient") && after.contains("> Two sources"));
    assert_eq!(
        remove_effects(&mut doc, &[gradient]),
        Err(GeneratedEditError::NothingGenerated(gradient))
    );
}

#[test]
fn bake_and_remove_leave_the_other_lines_of_a_motion_block_moving() {
    const MOVING: &str = "HikariSub Source 1

[style Default]
font: 48 Arial

@k3m5x2qa 1 2
style: Default
> One

@k3m5x2qb 3 4
style: Default
> Two

[motion m3m6k2qa]
source: k3m5x2qa
source: k3m5x2qb
track:
  0 0 100 100 0
";
    let opened = open(MOVING, &includes());
    let (before, made) = compiled(&opened);
    let one = id_of(&opened, "k3m5x2qa");

    let mut baked = opened.clone();
    assert_eq!(bake(&mut baked, &made, &[one]).unwrap().line_count(), 2);
    let mut removed = opened.clone();
    assert_eq!(remove_effects(&mut removed, &[one]), Ok(1));
    for doc in [&baked, &removed] {
        let left = compiled(doc).1;
        let left: Vec<&str> = left.lines.keys().map(|id| id.as_str()).collect();
        assert_eq!(left, ["k3m5x2qb"]);
    }
    assert_eq!(compiled(&baked).0, before);
}

#[test]
fn a_karaoke_blocks_lines_follow_an_edit_of_it() {
    let mut session = DocumentSession::new(open(SOURCE, &includes()), false);
    let shown = |doc: &SubtitleDocument, id: &str| -> Vec<String> {
        let binding = HssBinding::of(doc).unwrap();
        let lines = doc
            .lines()
            .filter(|line| binding.hss_id(line.id).is_some_and(|h| h.as_str() == id));
        lines.map(|line| text(&line.text)).collect()
    };
    let before = saved(session.document());
    run(&mut session, |doc| {
        let edited = edit_hss(doc, |hss| -> Result<(), ()> {
            for block in &mut hss.blocks {
                let HssBlock::Karaoke(karaoke) = block else {
                    continue;
                };
                if karaoke.id.as_str() == "r6m2q4za" {
                    karaoke.kanji.clear();
                    karaoke.translation = Some("A light".to_owned());
                } else {
                    karaoke.kanji.push(KanjiGroup {
                        syllable_count: 1,
                        text: "野".to_owned(),
                    });
                }
            }
            Ok(())
        });
        edited.is_ok()
    });
    let doc = session.document();
    assert_eq!(shown(doc, "r6m2q4za").last().unwrap(), "A light");
    assert_eq!(shown(doc, "r6m2q4za").len(), 2);
    assert_eq!(shown(doc, "r6m2q4zb").last().unwrap(), "{\\k300}野");
    let after = saved(doc);
    let reopened = open(&after, &includes());
    for id in ["r6m2q4za", "r6m2q4zb"] {
        assert_eq!(shown(&reopened, id), shown(doc, id));
    }
    assert!(session.undo());
    assert_eq!(saved(session.document()), before);
}

#[test]
fn baked_lines_bring_the_styles_their_generator_made() {
    let mut doc = open(SOURCE, &includes());
    let (_, mut made) = compiled(&doc);
    let source = id_of(&doc, "k3m5x2qa");
    let style = |name: &str| {
        let sections = doc.parts().sections.iter();
        let mut records = sections.flat_map(|section| section.records.iter());
        let found = records.find_map(|record| match record {
            Record::Style(style) => Some(StyleRecord::clone(style)),
            _ => None,
        });
        let mut style = found.unwrap();
        style.name = name.into();
        style.fields[0] = name.into();
        style
    };
    made.styles = Arc::new(vec![
        style("Default-furigana"),
        style("Unused"),
        style("Hebrew"),
    ]);
    for line in Arc::make_mut(&mut made.lines).values_mut().flatten() {
        line.style = "Default-furigana".to_owned();
    }
    bake(&mut doc, &made, &[source]).unwrap();
    let styles: Vec<String> = parse_hss(saved(&doc).as_bytes())
        .document
        .blocks
        .into_iter()
        .filter_map(|block| match block {
            HssBlock::Style(style) => Some(style.name),
            _ => None,
        })
        .collect();
    assert_eq!(styles, ["Default", "Graphed", "Hebrew", "Default-furigana"]);
}
