use hikari_ass::load_ass;
use hikari_document::SubtitleDocument;
use hikari_hss::{
    AssBlock, AssExtraDataEntry, BlockMeta, CompileError, CompileOptions, GeneratedAssLine,
    GeneratorContext, HssBlock, HssDocument, HssId, LineSource, NoopGeneratorProvider, StyleBlock,
    TextDirection, compile_to_ass, generated_ass_line_from_line,
};
use hikari_subtitle::{Line, LineId};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::{Arc, Mutex, OnceLock, PoisonError};

/// `blocks` as the ASS Document an `.ass` tool would find them in: the file's Script Info and
/// styles, the Lines' extradata, karaoke, templates and graphs as Comment Lines, and no direction
/// marks, which compile adds to the output.
pub fn source_document(
    blocks: impl IntoIterator<Item = HssBlock>,
    ctx: &GeneratorContext<'_>,
) -> Result<SubtitleDocument, CompileError> {
    Ok(compiled_sources(blocks, ctx)?.0)
}

/// The data of every Line of the file, with its place in the file.
#[derive(Default)]
struct DataOfLines(OnceLock<HashMap<HssId, Vec<(usize, AssExtraDataEntry)>>>);

impl DataOfLines {
    fn of(&self, file: &HssDocument) -> &HashMap<HssId, Vec<(usize, AssExtraDataEntry)>> {
        self.0.get_or_init(|| {
            let every_data = file.blocks.iter().filter_map(|block| match block {
                HssBlock::Ass(ass) => Some(&ass.data),
                _ => None,
            });
            let mut by_line: HashMap<_, Vec<_>> = HashMap::new();
            for (at, entry) in every_data.flatten().enumerate() {
                let of_line = by_line.entry(entry.line_id.clone()).or_default();
                of_line.push((at, entry.clone()));
            }
            by_line
        })
    }
}

fn data_of(blocks: &[HssBlock], ctx: &GeneratorContext<'_>) -> Vec<AssExtraDataEntry> {
    let data = ctx.run.shared::<DataOfLines>();
    let data = data.of(ctx.doc);
    let ids: HashSet<&HssId> = blocks.iter().filter_map(HssBlock::id).collect();
    let mut found: Vec<_> = ids
        .iter()
        .filter_map(|id| data.get(*id))
        .flatten()
        .collect();
    found.sort_by_key(|(at, _)| *at);
    found.into_iter().map(|(_, entry)| entry.clone()).collect()
}

fn compiled_sources(
    blocks: impl IntoIterator<Item = HssBlock>,
    ctx: &GeneratorContext<'_>,
) -> Result<(SubtitleDocument, Vec<LineSource>), CompileError> {
    let mut header = ctx.doc.header.clone();
    header.includes.clear();
    let styles = ctx.styles.iter().map(|style| {
        HssBlock::Style(StyleBlock {
            direction: TextDirection::Auto,
            ..style.clone()
        })
    });
    let mut blocks: Vec<HssBlock> = styles.chain(blocks).collect();
    let data = if blocks.iter().any(|block| matches!(block, HssBlock::Ass(_))) {
        Vec::new()
    } else {
        data_of(&blocks, ctx)
    };
    if !data.is_empty() {
        blocks.push(HssBlock::Ass(AssBlock {
            info: Vec::new(),
            data,
            sections: Vec::new(),
            meta: BlockMeta::default(),
        }));
    }
    let document = HssDocument {
        source: Arc::clone(&ctx.doc.source),
        encoding: ctx.doc.encoding,
        version: ctx.doc.version,
        read_only: Vec::new(),
        header,
        blocks,
    };
    let options = CompileOptions {
        include_sources_for_aegisub: true,
        ..CompileOptions::default()
    };
    let compiled = compile_to_ass(&document, None, &NoopGeneratorProvider, &options)?;
    let document = SubtitleDocument::new(load_ass(&compiled.ass_bytes).document);
    Ok((document, compiled.sources))
}

/// The whole file as [`source_document`] shows it, made once for each compile. Karaoke is there as its source
/// Comment Line, and its kanji and translation as Lines in their own styles.
pub struct WholeFile {
    document: Mutex<SubtitleDocument>,
    lines: Vec<(LineId, HssId)>,
}

impl WholeFile {
    pub fn of(ctx: &GeneratorContext<'_>) -> Result<Arc<Self>, CompileError> {
        type Made = OnceLock<Result<Arc<WholeFile>, CompileError>>;
        let made = ctx.run.shared::<Made>();
        made.get_or_init(|| Self::new(ctx).map(Arc::new)).clone()
    }

    fn new(ctx: &GeneratorContext<'_>) -> Result<Self, CompileError> {
        let (mut document, sources) = compiled_sources(ctx.blocks.iter().cloned(), ctx)?;
        let mut lines = Vec::with_capacity(sources.len());
        let mut shown_karaoke = BTreeSet::new();
        for (at, (line, source)) in document.lines().zip(&sources).enumerate() {
            let follows_its_source = at > 0
                && sources[at - 1].is_for_aegisub
                && sources[at - 1].block == source.block
                && !source.is_for_aegisub;
            if follows_its_source {
                shown_karaoke.insert(line.id);
            } else {
                lines.push((line.id, source.block.clone()));
            }
        }
        document.remove_lines_if(|line| shown_karaoke.contains(&line.id));
        let document = Mutex::new(document);
        Ok(Self { document, lines })
    }

    pub fn document(&self) -> SubtitleDocument {
        let document = self.document.lock();
        document.unwrap_or_else(PoisonError::into_inner).clone()
    }

    /// Every Line with the block it comes from, in file order.
    pub fn lines(&self) -> &[(LineId, HssId)] {
        &self.lines
    }
}

/// `text` with `instead` for each line break, which would end the Line in an ASS.
pub(crate) fn on_one_line(text: &str, instead: &str) -> String {
    let text = text.replace("\r\n", "\n");
    text.replace(['\r', '\n'], instead)
}

/// A Line a tool made, as compile takes it. Scripts can put line breaks anywhere.
pub fn generated_line(line: &Line) -> GeneratedAssLine {
    let line = generated_ass_line_from_line(line);
    GeneratedAssLine {
        style: on_one_line(&line.style, " "),
        actor: on_one_line(&line.actor, " "),
        effect: on_one_line(&line.effect, " "),
        text: on_one_line(&line.text, "\\N"),
        ..line
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hikari_hss::{CompileRun, parse_hss};

    #[test]
    fn a_tool_finds_its_source_with_the_files_styles_and_no_other_lines() {
        let source = "HikariSub Source 1\nseed: a2b3c4d5\nplayres: 1920 1080\n\n[style Romaji]\nfont: 60 Arial\ndirection: rtl\n\n@p7d4n2ce 1:00 1:02\nstyle: Romaji\n> one\n\n@p7d4n2cf 1:03 1:04\nstyle: Romaji\n> two\n";
        let doc = parse_hss(source.as_bytes()).document;
        let styles: Vec<StyleBlock> = doc
            .blocks
            .iter()
            .filter_map(|block| match block {
                HssBlock::Style(style) => Some(style.clone()),
                _ => None,
            })
            .collect();
        let ctx = GeneratorContext {
            doc: &doc,
            blocks: &doc.blocks,
            styles: &styles,
            run: &CompileRun::default(),
            derived_seed: 0,
            lua_seed_53: 0,
            include_sources_for_aegisub: false,
            forced_only: false,
            no_sdh: false,
        };
        let last = doc.blocks.last().cloned();
        let scratch = source_document(last, &ctx).expect("it compiles");
        let lines: Vec<_> = scratch.lines().map(|line| generated_line(line)).collect();
        assert_eq!(lines.len(), 1);
        assert_eq!(
            (&*lines[0].text, &*lines[0].style),
            ("two", "Romaji"),
            "no direction mark"
        );
        let broken = generated_line(&Line {
            text: b"a\r\nb\nc".to_vec(),
            actor: b"d\re".to_vec(),
            ..Line::default()
        });
        assert_eq!((&*broken.text, &*broken.actor), ("a\\Nb\\Nc", "d e"));
    }
}
