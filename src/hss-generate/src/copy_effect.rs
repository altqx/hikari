use crate::Inputs;
use crate::motion::covers;
use hikari_document::SubtitleDocument;
use hikari_hss::{BlockMeta, HssBlock, HssDocument, HssId, TemplateBlock};
use hikari_hss_session::{
    HssBinding, edit_hss, edit_karaoke, generator_of, give_copy, insert_block, is_effect_line,
    note_left_out, release_effects,
};
use hikari_subtitle::{Line, LineId, Record, SharedLine};
use std::collections::{BTreeMap, BTreeSet};

/// What makes the generated Lines of one source, for [`paste_effect`]. It stays usable after its file closes.
#[derive(Debug, Clone, PartialEq)]
pub enum CopiedEffect {
    /// An effect or motion block.
    Block(Box<HssBlock>),
    /// A style with the templates and graphs that run on it.
    Style {
        fields: Vec<Vec<u8>>,
        name: String,
        makers: Vec<HssBlock>,
    },
}

/// What [`paste_effect`] did with the Lines it was given.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct PastedEffect {
    pub lines: usize,
    /// How many of `lines` had another effect or motion, which is gone.
    pub replaced: usize,
    /// The motion track doesn't reach these.
    pub outside_track: usize,
    /// A graph names these, so it makes their Lines.
    pub chosen_by_graph: usize,
    /// These can't have it: effects are for ordinary Lines, templates for karaoke.
    pub unfit: usize,
}

fn style_fields(document: &SubtitleDocument, name: &str) -> Option<Vec<Vec<u8>>> {
    let sections = document.parts().sections.iter();
    let mut records = sections.flat_map(|section| section.records.iter());
    records.find_map(|record| match record {
        Record::Style(style) if style.name == name.as_bytes() => Some(style.fields.clone()),
        _ => None,
    })
}

/// The effect or motion of `line`, else its style with the templates and graphs of the file that run on it.
pub fn copy_effect(document: &SubtitleDocument, line: LineId) -> Option<CopiedEffect> {
    let binding = HssBinding::of(document)?;
    let makers = binding.line_makers(document).of(line);
    let is_effect = |block: &&&HssBlock| matches!(block, HssBlock::Effect(_) | HssBlock::Motion(_));
    if let Some(&block) = makers.iter().find(is_effect) {
        return Some(CopiedEffect::Block(Box::new(block.clone())));
    }
    let (name, mut makers) = match binding.karaoke_block(line) {
        Some(karaoke) => (karaoke.style.clone(), makers),
        None => {
            let name = String::from_utf8(document.line(line)?.style.to_vec()).ok()?;
            let runs = |block: &&HssBlock| is_graph(block) && runs_on(block, &name);
            let graphs = binding.hss().blocks.iter().filter(runs).collect();
            (name, graphs)
        }
    };
    makers.retain(|block| !names_its_lines(block));
    if makers.is_empty() {
        return None;
    }
    Some(CopiedEffect::Style {
        fields: style_fields(document, &name)?,
        makers: makers.into_iter().cloned().collect(),
        name,
    })
}

/// Whether it is a graph for Lines that it names, whatever their style.
fn names_its_lines(block: &HssBlock) -> bool {
    matches!(block, HssBlock::Graph(graph) if graph.scope().targets_lines())
}

fn is_graph(block: &HssBlock) -> bool {
    matches!(block, HssBlock::Graph(_))
}

fn is_same_maker(a: &HssBlock, b: &HssBlock) -> bool {
    match (a, b) {
        (HssBlock::Template(a), HssBlock::Template(b)) => {
            let as_b = TemplateBlock {
                id: b.id.clone(),
                meta: b.meta.clone(),
                ..a.clone()
            };
            as_b == *b
        }
        (HssBlock::Graph(a), HssBlock::Graph(b)) => {
            (&a.name, &a.style, &a.seed, &a.body) == (&b.name, &b.style, &b.seed, &b.body)
        }
        _ => false,
    }
}

fn runs_on(block: &HssBlock, style: &str) -> bool {
    match block {
        HssBlock::Template(template) => template.selects(style),
        HssBlock::Graph(graph) => graph.selects(style) && !names_its_lines(block),
        _ => false,
    }
}

fn made_the_same(hss: &HssDocument, style: &str, makers: &[HssBlock]) -> bool {
    let own: Vec<&HssBlock> = hss.blocks.iter().filter(|b| runs_on(b, style)).collect();
    let same = |(own, maker): (&&HssBlock, &HssBlock)| is_same_maker(own, maker);
    own.len() == makers.len() && own.iter().zip(makers).all(same)
}

fn for_style(block: &HssBlock, name: &str, id: HssId) -> HssBlock {
    let mut block = block.clone();
    match &mut block {
        HssBlock::Template(template) => {
            template.id = id;
            template.all = false;
            template.styles = vec![name.to_owned()];
            template.meta = BlockMeta::edited_default();
        }
        HssBlock::Graph(graph) => {
            graph.id = id;
            graph.style = Some(name.to_owned());
            graph.meta = BlockMeta::edited_default();
        }
        _ => {}
    }
    block
}

fn unused_ids(binding: &HssBinding, count: usize) -> Option<Vec<HssId>> {
    let mut ids = BTreeSet::new();
    while ids.len() < count {
        ids.insert(binding.id_for_block().ok()?);
    }
    Some(ids.into_iter().collect())
}

fn paste_block(
    document: &mut SubtitleDocument,
    lines: &[LineId],
    block: &HssBlock,
    inputs: &Inputs,
) -> Option<PastedEffect> {
    let binding = HssBinding::of(document)?.clone();
    let joins = match block {
        HssBlock::Effect(effect) => effect.sources.len() > 1,
        _ => true,
    };
    let chosen = binding.hss().lines_chosen_by_graphs();
    let mut pasted = PastedEffect::default();
    let mut sources = Vec::new();
    for &line in lines {
        let shown = document.line(line)?;
        if !is_effect_line(document, &binding, line) {
            pasted.unfit += 1;
            continue;
        }
        let source = binding.id_for(line).ok()?;
        let held = generator_of(binding.hss(), &source);
        if held.is_none() && chosen.contains(&source) {
            pasted.chosen_by_graph += 1;
            continue;
        }
        if let HssBlock::Motion(motion) = block
            && covers(motion, document, shown, inputs) == Some(false)
        {
            pasted.outside_track += 1;
            continue;
        }
        match held {
            Some(held) if held == block => continue,
            Some(_) => pasted.replaced += 1,
            None => {}
        }
        sources.push(source);
    }
    pasted.lines = sources.len();
    if sources.is_empty() {
        return Some(pasted);
    }
    let mut block = block.clone();
    let groups: Vec<Vec<HssId>> = if joins {
        vec![sources.clone()]
    } else {
        sources.iter().map(|source| vec![source.clone()]).collect()
    };
    let mut ids = unused_ids(&binding, groups.len() * 2)?.into_iter();
    let is_shared = |block: &HssBlock| matches!(block, HssBlock::Template(_) | HssBlock::Graph(_));
    let mut left_out = 0;
    let edited = edit_hss(document, |hss| {
        left_out = release_effects(hss, &sources, is_shared);
        for group in groups {
            let id = ids.next().ok_or(())?;
            let seed = ids.next().ok_or(())?;
            if let HssBlock::Effect(effect) = &mut block {
                effect.seed = effect.seed.as_ref().map(|_| seed);
            }
            give_copy(hss, block.clone(), id, group);
        }
        Ok::<(), ()>(())
    });
    edited.ok()?;
    note_left_out(document, left_out);
    Some(pasted)
}

/// The name the copied style gets in this file, and whether the file has it with the same templates and graphs.
fn style_here(document: &SubtitleDocument, name: &str, makers: &[HssBlock]) -> (String, bool) {
    let hss = HssBinding::of(document).map(HssBinding::hss);
    let has_style = |name: &str| style_fields(document, name).is_some();
    if has_style(name) && hss.is_some_and(|hss| made_the_same(hss, name, makers)) {
        return (name.to_owned(), true);
    }
    let names_it = |block: &HssBlock, name: &str| match block {
        HssBlock::Template(template) => template.styles.iter().any(|style| style == name),
        HssBlock::Graph(graph) => graph.style.as_deref() == Some(name),
        _ => false,
    };
    let is_free = |name: &String| {
        !has_style(name) && hss.is_none_or(|hss| !hss.blocks.iter().any(|b| names_it(b, name)))
    };
    let numbered = (2..).map(|number| format!("{name} {number}"));
    let mut names = std::iter::once(name.to_owned()).chain(numbered);
    let free = names.find(is_free);
    (free.unwrap_or_else(|| name.to_owned()), false)
}

fn paste_style(
    document: &mut SubtitleDocument,
    lines: &[LineId],
    fields: &[Vec<u8>],
    name: &str,
    makers: &[HssBlock],
) -> Option<PastedEffect> {
    let binding = HssBinding::of(document)?.clone();
    let (name, is_known) = style_here(document, name, makers);
    let fits_lines = makers.iter().any(is_graph);
    let own_makers = binding.line_makers(document);
    let mut pasted = PastedEffect::default();
    let mut karaoke = BTreeMap::new();
    let mut restyled: Vec<Line> = Vec::new();
    let mut sources = Vec::new();
    for &line in lines {
        let id = binding.hss_id(line);
        let block = binding.karaoke_block(line);
        let style = match block {
            Some(block) => {
                if karaoke.contains_key(&block.id) {
                    continue;
                }
                block.style.clone()
            }
            None => {
                if !fits_lines || !is_effect_line(document, &binding, line) {
                    pasted.unfit += 1;
                    continue;
                }
                String::from_utf8_lossy(&document.line(line)?.style).into_owned()
            }
        };
        let has_effect = id.is_some_and(|id| generator_of(binding.hss(), &id).is_some());
        if is_known && style == name && !has_effect {
            continue;
        }
        pasted.replaced += usize::from(!own_makers.of(line).is_empty());
        pasted.lines += 1;
        if let Some(block) = block {
            karaoke.insert(block.id.clone(), line);
        } else {
            sources.push(binding.id_for(line).ok()?);
            restyled.push(Line {
                style: name.clone().into_bytes().into(),
                edited: true,
                ..Line::clone(document.line(line)?)
            });
        }
    }
    if pasted.lines == 0 {
        return Some(pasted);
    }
    if !is_known {
        let mut fields = fields.to_vec();
        *fields.first_mut()? = name.clone().into_bytes();
        if !document.append_style(fields) {
            return None;
        }
    }
    let ids = unused_ids(&binding, makers.len())?;
    let restyled_sources: Vec<HssId> = karaoke.keys().chain(&sources).cloned().collect();
    let mut left_out = 0;
    let edited = edit_hss(document, |hss| {
        left_out = release_effects(hss, &restyled_sources, |block| {
            runs_on(block, &name) || names_its_lines(block)
        });
        if !is_known {
            for (maker, id) in makers.iter().zip(ids) {
                insert_block(hss, for_style(maker, &name, id));
            }
        }
        Ok::<(), ()>(())
    });
    edited.ok()?;
    for &line in karaoke.values() {
        edit_karaoke(document, line, |block| block.style.clone_from(&name)).ok()?;
    }
    note_left_out(document, left_out);
    let mut restyled = restyled.into_iter();
    restyled
        .all(|line| document.replace_line(SharedLine::new(line)))
        .then_some(pasted)
}

/// Gives each of `lines` what `copied` holds, in place of its own effect or motion. `None` when the file can't take
/// it. Run it in a Command.
pub fn paste_effect(
    document: &mut SubtitleDocument,
    lines: &[LineId],
    copied: &CopiedEffect,
    inputs: &Inputs,
) -> Option<PastedEffect> {
    match copied {
        CopiedEffect::Block(block) => paste_block(document, lines, block, inputs),
        CopiedEffect::Style {
            fields,
            name,
            makers,
        } => paste_style(document, lines, fields, name, makers),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hikari_ass::load_ass;
    use hikari_hss::TemplaterKind;
    use hikari_hss_session::{convert_to_hss, karaoke_to_blocks, open_hss, templates_to_blocks};
    use hikari_motion_data::FrameTimes;

    const HEAD: &str = "HikariSub Source 1\nseed: q4m7d2xa\n\n[style Default]\nfont: 72 Arial\n\n";
    const KARAOKE: &str = "[karaoke kkkkkkkk] 1 2\nstyle: OP\n~ 0 la\n\n";

    fn open(blocks: &str) -> SubtitleDocument {
        let loaded = open_hss(format!("{HEAD}{blocks}").as_bytes(), None);
        SubtitleDocument::new(loaded.document)
    }

    fn line(id: &str, start: u32) -> String {
        format!("@{id} {start} {}\nstyle: Default\n> {id}\n\n", start + 1)
    }

    fn lines_of(document: &SubtitleDocument) -> Vec<LineId> {
        document.lines().map(|line| line.id).collect()
    }

    /// The saved file, which has to read back without a problem.
    fn saved(document: &SubtitleDocument) -> HssDocument {
        let save = HssBinding::of(document).unwrap().encode(document).unwrap();
        let read = hikari_hss::parse_hss(&save.bytes);
        assert_eq!(read.diagnostics, []);
        read.document
    }

    fn effects(hss: &HssDocument) -> Vec<(HssId, Option<HssId>, Vec<String>)> {
        let effects = hss.blocks.iter().filter_map(|block| match block {
            HssBlock::Effect(effect) => Some((
                effect.id.clone(),
                effect.seed.clone(),
                effect.sources.iter().map(|id| id.to_string()).collect(),
            )),
            _ => None,
        });
        effects.collect()
    }

    #[test]
    fn an_effect_goes_on_every_line_in_place_of_what_it_had() {
        let blocks = [
            line("aaaaaaaa", 1),
            line("bbbbbbbb", 2),
            line("cccccccc", 3),
            line("dddddddd", 4),
            KARAOKE.replace("OP", "Default"),
            "[graph gggggggg] Dots\nbody:\n  {\"target\": \"lines\", \"sources\": [{\"id\": \"dddddddd\"}]}\n\n"
                .into(),
            "[effect eeeeeeee] frames\nsource: aaaaaaaa\nseed: ssssssss\nanimations: bake\n\n"
                .into(),
            "[effect ffffffff] gradient\nsource: bbbbbbbb\nsource: cccccccc\nmode: by-line\n\n"
                .into(),
            "[change hhhhhhhh]\nsource: bbbbbbbb\nby: ffffffff\nat: strip 1\nwas-layer: 0\nlayer: 4\n"
                .into(),
        ];
        let mut document = open(&blocks.concat());
        let lines = lines_of(&document);
        assert_eq!(copy_effect(&document, lines[3]), None);
        let copied = copy_effect(&document, lines[0]).unwrap();
        let pasted = paste_effect(&mut document, &lines, &copied, &Inputs::default());
        let expected = PastedEffect {
            lines: 2,
            replaced: 2,
            chosen_by_graph: 1,
            unfit: 1,
            ..PastedEffect::default()
        };
        assert_eq!(pasted, Some(expected));
        let saved = saved(&document);
        let is_change = |block: &HssBlock| matches!(block, HssBlock::Change(_));
        assert!(
            !saved.blocks.iter().any(is_change),
            "of the replaced effect"
        );
        let made = effects(&saved);
        let sources: Vec<&str> = made.iter().map(|(_, _, sources)| &*sources[0]).collect();
        assert_eq!(sources, ["aaaaaaaa", "bbbbbbbb", "cccccccc"]);
        let ids: BTreeSet<&HssId> = made
            .iter()
            .flat_map(|(id, seed, _)| [Some(id), seed.as_ref()])
            .flatten()
            .collect();
        assert_eq!(ids.len(), 6, "own ids and own seeds: {made:?}");
    }

    #[test]
    fn motion_goes_only_where_its_track_reaches() {
        let motion = "[motion mmmmmmmm]\nsource: aaaaaaaa\nfps: 10\nsize: 1920 1080\nframes: 10 29\n\
                      track:\n";
        let track = "  100 200 100 100 0\n".repeat(20);
        let lines = [
            line("aaaaaaaa", 1),
            line("bbbbbbbb", 2),
            line("cccccccc", 3),
        ];
        let mut document = open(&format!("{}{motion}{track}", lines.concat()));
        let copied = copy_effect(&document, lines_of(&document)[0]).unwrap();
        let inputs = Inputs {
            frame_times: FrameTimes::from_fps(10.0),
            ..Inputs::default()
        };
        let targets = &lines_of(&document)[1..];
        let pasted = paste_effect(&mut document, targets, &copied, &inputs).unwrap();
        assert_eq!((pasted.lines, pasted.outside_track), (1, 1));
        let saved = saved(&document);
        let motions = saved.blocks.iter().filter_map(|block| match block {
            HssBlock::Motion(motion) => Some(motion.sources.len()),
            _ => None,
        });
        assert_eq!(motions.collect::<Vec<_>>(), [2]);
    }

    #[test]
    fn karaoke_takes_the_style_with_its_templates_also_into_another_file() {
        let style = "[style OP]\nfont: 50 Arial\n\n";
        let template = "[template tttttttt]\nclass: syl\nstyle: OP\nbody:\n  {\\\\bord2}\n";
        let source = open(&format!("{style}{KARAOKE}{template}"));
        let copied = copy_effect(&source, lines_of(&source)[0]).unwrap();

        let other = KARAOKE.replace("kkkkkkkk", "llllllll");
        let plain = other.replace("OP", "Default");
        let more_karaoke = KARAOKE.replace("OP", "Default");
        let mut files = [
            (
                open(&format!("{style}{other}{more_karaoke}{template}")),
                "OP",
                1,
            ),
            (open(&format!("{plain}{more_karaoke}")), "OP", 1),
            (open(&format!("{style}{plain}{KARAOKE}")), "OP 2", 1),
        ];
        for (document, name, templates) in &mut files {
            let targets: Vec<LineId> = lines_of(document);
            paste_effect(document, &targets, &copied, &Inputs::default()).unwrap();
            let saved = saved(document);
            for block in &saved.blocks {
                if let HssBlock::Karaoke(karaoke) = block {
                    assert_eq!(karaoke.style, *name);
                }
            }
            let selecting = saved.blocks.iter().filter(|block| runs_on(block, name));
            assert_eq!(selecting.count(), *templates, "{name}");
        }
    }

    #[test]
    fn karaoke_that_was_converted_gives_and_takes_effects_without_reopening() {
        let ass = "[Script Info]\nScriptType: v4.00+\n\n[V4+ Styles]\n\
            Format: Name, Fontname, Fontsize, PrimaryColour, SecondaryColour, OutlineColour, BackColour, Bold, Italic, Underline, StrikeOut, ScaleX, ScaleY, Spacing, Angle, BorderStyle, Outline, Shadow, Alignment, MarginL, MarginR, MarginV, Encoding\n\
            Style: OP,Arial,50,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n\
            Style: ED,Arial,50,&H00FFFFFF,&H000000FF,&H00000000,&H00000000,0,0,0,0,100,100,0,0,1,2,2,2,10,10,10,1\n\n[Events]\n\
            Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
            Comment: 0,0:00:00.00,0:00:00.00,OP,,0,0,0,template syl,{\\fscx!math.random(100)!}\n\
            Dialogue: 0,0:00:01.00,0:00:02.00,OP,,0,0,0,,{\\k50}la{\\k50}la\n\
            Dialogue: 0,0:00:03.00,0:00:04.00,ED,,0,0,0,,{\\k50}lo{\\k50}lo\n";
        let mut document = SubtitleDocument::new(load_ass(ass.as_bytes()).document);
        let conversion = convert_to_hss(&document, "song.ass".as_ref()).unwrap();
        document.set_native(Some(conversion.native));
        assert_eq!(karaoke_to_blocks(&mut document), 2);
        assert_eq!(
            templates_to_blocks(&mut document, TemplaterKind::Aegisub),
            1
        );

        let lines = lines_of(&document);
        let copied = copy_effect(&document, lines[0]).expect("a template runs on it");
        paste_effect(&mut document, &lines[1..], &copied, &Inputs::default()).unwrap();
        let saved = saved(&document);
        let styles = saved.blocks.iter().filter_map(|block| match block {
            HssBlock::Karaoke(karaoke) => Some(&*karaoke.style),
            _ => None,
        });
        assert_eq!(styles.collect::<Vec<_>>(), ["OP", "OP"]);
    }
}
