use hikari_ass::load_ass;
use hikari_document::SubtitleDocument;
use hikari_hss::{
    AssBlock, BlockMeta, CompileError, CompileOptions, GeneratedAssLine, GeneratorContext,
    HssBlock, HssDocument, HssId, NoopGeneratorProvider, StyleBlock, TextDirection, compile_to_ass,
};
use hikari_subtitle::Line;

/// `blocks` as the ASS Document an `.ass` tool would find them in: the file's Script Info and
/// styles, the Lines' extradata, karaoke, templates and graphs as Comment Lines, and no direction
/// marks, which compile adds to the output.
pub fn source_document(
    blocks: impl IntoIterator<Item = HssBlock>,
    ctx: &GeneratorContext<'_>,
) -> Result<SubtitleDocument, CompileError> {
    let mut header = ctx.doc.header.clone();
    header.includes.clear();
    let styles = ctx.styles.iter().map(|style| {
        HssBlock::Style(StyleBlock {
            direction: TextDirection::Auto,
            ..style.clone()
        })
    });
    let mut blocks: Vec<HssBlock> = styles.chain(blocks).collect();
    let ids: Vec<&HssId> = blocks.iter().filter_map(HssBlock::id).collect();
    let every_data = ctx.doc.blocks.iter().filter_map(|block| match block {
        HssBlock::Ass(ass) => Some(&ass.data),
        _ => None,
    });
    let data: Vec<_> = every_data
        .flatten()
        .filter(|entry| ids.contains(&&entry.line_id))
        .cloned()
        .collect();
    if !data.is_empty() {
        blocks.push(HssBlock::Ass(AssBlock {
            info: Vec::new(),
            data,
            sections: Vec::new(),
            meta: BlockMeta::default(),
        }));
    }
    let document = HssDocument {
        header,
        blocks,
        ..ctx.doc.clone()
    };
    let options = CompileOptions {
        include_sources_for_aegisub: true,
        ..CompileOptions::default()
    };
    let compiled = compile_to_ass(&document, None, &NoopGeneratorProvider, &options)?;
    Ok(SubtitleDocument::new(
        load_ass(&compiled.ass_bytes).document,
    ))
}

/// A Line a tool made, as compile takes it.
pub fn generated_line(line: &Line) -> GeneratedAssLine {
    let text = |bytes: &[u8]| String::from_utf8_lossy(bytes).into_owned();
    GeneratedAssLine {
        comment: line.comment,
        layer: line.layer.value,
        start: line.start.value,
        end: line.end.value,
        style: text(&line.style),
        actor: text(&line.actor),
        margin_left: line.margin_left.value,
        margin_right: line.margin_right.value,
        margin_vertical: line.margin_vertical.value,
        effect: text(&line.effect),
        text: text(&line.text),
        extradata: line
            .extra
            .iter()
            .map(|entry| (text(&entry.key), entry.value.clone()))
            .collect(),
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use hikari_hss::parse_hss;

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
            styles: &styles,
            derived_seed: 0,
            lua_seed_53: 0,
            include_sources_for_aegisub: false,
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
    }
}
