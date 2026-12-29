use std::collections::HashMap;
use std::sync::Arc;

use hikari_document::SubtitleDocument;
use hikari_grid_core::{
    SourceKind, SourceNote, SourceRow, SourceRows, SourceTool, StripSyllable,
    without_override_blocks,
};
use hikari_hss::{EffectKind, HssBlock, HssId, KaraokeBlock, NoteKind};
use hikari_hss_session::{HssBinding, HssRowKind, KaraokePart, RowRef};
use hikari_subtitle::{Line, LineId};

/// What the `.hss` behind `document` says about its Lines, or `None` for every other format.
pub(crate) fn source_rows(document: &SubtitleDocument) -> Option<SourceRows> {
    let binding = HssBinding::of(document)?;
    let notes = open_notes(&binding.hss().blocks);
    let tools = source_tools(&binding.hss().blocks);
    let mut rows = HashMap::new();
    let mut last_block: Option<LineId> = None;
    for facts in binding.rows(document, None) {
        let RowRef::Line(line) = facts.row else {
            continue;
        };
        let id = binding.hss_id(line);
        let kind = match facts.kind {
            HssRowKind::KaraokeBlock => {
                last_block = Some(line);
                let karaoke = binding.karaoke_block(line);
                karaoke.map(|karaoke| SourceKind::Karaoke(strip_syllables(karaoke)))
            }
            HssRowKind::KaraokePart(part) => last_block.map(|block| SourceKind::KaraokePart {
                block,
                translation: part == KaraokePart::Translation,
            }),
            HssRowKind::IncludedLine => facts.include.map(|file| SourceKind::Included { file }),
            _ => None,
        };
        let mut row = SourceRow {
            kind,
            ..SourceRow::default()
        };
        let is_part = matches!(row.kind, Some(SourceKind::KaraokePart { .. }));
        if let Some(notes) = id
            .as_ref()
            .and_then(|id| notes.get(id))
            .filter(|_| !is_part)
        {
            row.open_notes.clone_from(notes);
        }
        row.tool = id
            .as_ref()
            .and_then(|id| tools.get(id).copied())
            .filter(|_| !is_part);
        if row != SourceRow::default() {
            rows.insert(line, row);
        }
    }
    Some(Arc::new(rows))
}

/// The syllables of the karaoke block that `line` shows or is a part of, as it is typed now.
pub(crate) fn typed_syllables(
    document: &SubtitleDocument,
    line: &Line,
) -> Option<Vec<StripSyllable>> {
    let binding = HssBinding::of(document)?;
    binding
        .typed_karaoke_block(line)
        .as_ref()
        .map(strip_syllables)
}

/// True when only blocks that say nothing about the Lines differ, such as chapters and mux tracks.
pub(crate) fn same_source_rows(before: &SubtitleDocument, after: &SubtitleDocument) -> bool {
    let (Some(old), Some(new)) = (HssBinding::of(before), HssBinding::of(after)) else {
        return false;
    };
    let (sections, new_sections) = (&before.parts().sections, &after.parts().sections);
    sections.len() == new_sections.len()
        && sections
            .iter()
            .zip(new_sections)
            .all(|(a, b)| Arc::ptr_eq(a, b))
        && line_blocks(old).eq(line_blocks(new))
}

fn line_blocks(binding: &HssBinding) -> impl Iterator<Item = &HssBlock> {
    binding.hss().blocks.iter().filter(|block| {
        !matches!(
            block,
            HssBlock::Edition(_)
                | HssBlock::Chapter(_)
                | HssBlock::Mux(_)
                | HssBlock::MuxTrack(_)
                | HssBlock::MuxAttachment(_)
        )
    })
}

/// Open notes by the block they are about. QC notes reach the Grid with the Document's own.
fn open_notes(blocks: &[HssBlock]) -> HashMap<&HssId, Vec<SourceNote>> {
    let mut notes: HashMap<&HssId, Vec<SourceNote>> = HashMap::new();
    for block in blocks {
        if let HssBlock::Note(note) = block
            && !note.done
            && note.kind != NoteKind::Qc
            && let Some(line) = &note.line
        {
            notes.entry(line).or_default().push(SourceNote {
                review: note.kind == NoteKind::Review,
                text: note.text_lines.join("\n"),
            });
        }
    }
    notes
}

/// The tool that makes Lines from each source; the first one when there are more.
fn source_tools(blocks: &[HssBlock]) -> HashMap<&HssId, SourceTool> {
    let mut tools = HashMap::new();
    for block in blocks {
        let (sources, tool) = match block {
            HssBlock::Effect(effect) => match effect.kind {
                EffectKind::Gradient => (&effect.sources, SourceTool::Gradient),
                EffectKind::Layers => (&effect.sources, SourceTool::Layers),
                EffectKind::Frames => (&effect.sources, SourceTool::Frames),
                EffectKind::Other(_) => continue,
            },
            HssBlock::Motion(motion) => (&motion.sources, SourceTool::Motion),
            _ => continue,
        };
        for source in sources {
            tools.entry(source).or_insert(tool);
        }
    }
    tools
}

fn without_reading_and_tags(syllable: &str) -> String {
    let text = String::from_utf8_lossy(&without_override_blocks(syllable.as_bytes())).into_owned();
    match text.find(['|', '｜']) {
        Some(reading) => text[..reading].to_owned(),
        None => text,
    }
}

fn strip_syllables(karaoke: &KaraokeBlock) -> Vec<StripSyllable> {
    let length = (karaoke.end.microseconds() - karaoke.start.microseconds()).max(0) as u64 / 10_000;
    let mut boxes = Vec::with_capacity(karaoke.syllables.len());
    for (at, syllable) in karaoke.syllables.iter().enumerate() {
        let next = karaoke.syllables.get(at + 1);
        let end = next.map_or(length, |next| next.offset_cs);
        let highlights = syllable.highlights.iter().map(|h| h.offset_cs);
        let starts: Vec<u64> = std::iter::once(syllable.offset_cs)
            .chain(highlights)
            .collect();
        for (part, &start) in starts.iter().enumerate() {
            let part_end = starts.get(part + 1).copied().unwrap_or(end);
            boxes.push(StripSyllable {
                text: if part == 0 {
                    without_reading_and_tags(&syllable.text)
                } else {
                    String::new()
                },
                duration_ms: part_end.saturating_sub(start) * 10,
                word_break_after: syllable.word_break_after && part + 1 == starts.len(),
            });
        }
    }
    boxes
}

#[cfg(test)]
mod tests {
    use hikari_grid_core::{GridColumn, LineTableModel};
    use hikari_hss_session::open_hss;
    use hikari_subtitle::DocumentTime;

    use super::*;
    use crate::geometry::ColumnLayout;

    const SONG: &str = "HikariSub Source 1

[style Song]
font: 40 Arial

[karaoke kkkkkkkk] 0:01 0:03
style: Song
~ 0 ho
~ 50 shi
translation: star
";

    #[test]
    fn a_karaoke_row_shows_its_syllables_as_they_are_typed() {
        let document = SubtitleDocument::new(open_hss(SONG.as_bytes(), None).document);
        let mut model = LineTableModel::new();
        model.set_source_rows(source_rows(&document));
        model.set_document(&document, None);
        let shown = |model: &LineTableModel| match &model.source_row(0).unwrap().kind {
            Some(SourceKind::Karaoke(syllables)) => {
                let boxes = syllables.iter().map(|s| (s.text.clone(), s.duration_ms));
                boxes.collect::<Vec<_>>()
            }
            kind => panic!("{kind:?}"),
        };
        let boxes = |second: &str, ms| vec![("ho".to_owned(), 500), (second.to_owned(), ms)];
        assert_eq!(shown(&model), boxes("shi", 1500));

        let mut typed: Vec<Line> = document.lines().map(|line| (**line).clone()).collect();
        typed[0].text.extend_from_slice(b"ne");
        typed[0].end.value = DocumentTime::from_microseconds(2_000_000);
        let syllables = typed_syllables(&document, &typed[0]).unwrap();
        model.set_karaoke_draft(typed[0].clone(), syllables);
        assert_eq!(shown(&model), boxes("shine", 500));

        typed[1].text.extend_from_slice(b"s");
        let syllables = typed_syllables(&document, &typed[1]).unwrap();
        model.set_karaoke_draft(typed[1].clone(), syllables);
        assert_eq!(shown(&model), boxes("shi", 1500));
        let part = &model.source_row(1).unwrap().kind;
        assert!(matches!(part, Some(SourceKind::KaraokePart { .. })));
    }

    #[test]
    fn dragging_the_number_column_of_a_karaoke_grid_adds_only_the_drag() {
        let document = SubtitleDocument::new(open_hss(SONG.as_bytes(), None).document);
        let mut model = LineTableModel::new();
        model.set_source_rows(source_rows(&document));
        model.set_document(&document, None);
        let mut layout = ColumnLayout::new(20.0);
        layout.recompute(&model, 2, 0.0);
        let is_number = |col: &GridColumn| *col == GridColumn::Number;
        let number = layout.columns().iter().position(is_number).unwrap();
        let shown = layout.widths()[number];

        assert!(layout.karaoke_gutter() > 0.0);
        assert!(layout.resize_left_of_divider(number, shown + 1.0));
        layout.recompute(&model, 2, 0.0);
        assert_eq!(layout.widths()[number], shown + 1.0);
    }
}
