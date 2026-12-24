use std::collections::HashMap;
use std::ops::Range;

use hikari_ass::load_ass;
use hikari_hss::{HssBlock, HssId, parse_hss};
use hikari_subtitle::{LineFields as _, Record, SectionKind};

use crate::history::line_of_block;
use crate::hosts::discussion::TextLine;
use crate::text_diff::TextHunk;

/// Which text lines the Lines of a subtitle file are on, all counted from 0.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct LinePlaces {
    /// The text line that stands for each Line: a block's head in `.hss`.
    heads: Vec<usize>,
    /// The text lines that belong to a Line.
    blocks: Vec<(Range<usize>, usize)>,
    ids: Vec<HssId>,
}

/// Counts line feeds up to offsets that only grow.
struct LineCounter<'a> {
    text: &'a [u8],
    offset: usize,
    line: usize,
}

impl LineCounter<'_> {
    fn at(&mut self, offset: usize) -> usize {
        let offset = offset.clamp(self.offset, self.text.len());
        let passed = &self.text[self.offset..offset];
        self.line += passed.iter().filter(|&&byte| byte == b'\n').count();
        self.offset = offset;
        self.line
    }
}

impl LinePlaces {
    pub(crate) fn are_in(path: &str) -> bool {
        let path = path.to_lowercase();
        [".hss", ".ass", ".ssa"]
            .iter()
            .any(|end| path.ends_with(end))
    }

    /// Of no Lines when `path` isn't a subtitle file.
    pub fn read(file: &[u8], path: &str) -> Self {
        let path = path.to_lowercase();
        if path.ends_with(".hss") {
            Self::of_hss(file)
        } else if path.ends_with(".ass") || path.ends_with(".ssa") {
            Self::of_ass(file)
        } else {
            Self::default()
        }
    }

    fn of_ass(file: &[u8]) -> Self {
        let document = load_ass(file).document;
        let mut counter = LineCounter {
            text: &document.source,
            offset: 0,
            line: 0,
        };
        let sections = document.sections.iter();
        let events = sections.filter(|section| section.kind == SectionKind::Events);
        let records = events.flat_map(|section| section.records.iter());
        let heads: Vec<usize> = records
            .filter_map(|record| match record {
                Record::Line(line) => Some(counter.at(line.view().span.offset)),
                _ => None,
            })
            .collect();
        let blocks = heads.iter().enumerate();
        Self {
            blocks: blocks.map(|(row, &line)| (line..line + 1, row)).collect(),
            heads,
            ids: Vec::new(),
        }
    }

    fn of_hss(file: &[u8]) -> Self {
        let document = parse_hss(file).document;
        let mut counter = LineCounter {
            text: &document.source,
            offset: 0,
            line: 0,
        };
        let mut places = Self::default();
        let mut about: Vec<(Range<usize>, HssId)> = Vec::new();
        let mut first_of: HashMap<HssId, HssId> = HashMap::new();
        for block in &document.blocks {
            let Some(meta) = block.meta() else {
                continue;
            };
            let first = counter.at(meta.span.offset);
            let head = first + meta.leading_comments.len();
            let end = counter.at(meta.span.end()).max(head) + 1;
            if let Some((id, _)) = line_of_block(block) {
                places.blocks.push((first..end, places.heads.len()));
                places.heads.push(head);
                if let Some(group) = group_of(block) {
                    first_of.entry(group.clone()).or_insert_with(|| id.clone());
                }
                places.ids.push(id);
            }
            match block {
                HssBlock::Note(note) => {
                    about.extend(note.line.clone().map(|line| (first..end, line)));
                }
                HssBlock::Change(change) => about.push((first..end, change.source.clone())),
                HssBlock::Group(group) => about.push((first..end, group.id.clone())),
                _ => {}
            }
        }
        for (lines, id) in about {
            if let Some(row) = places.row_of(first_of.get(&id).unwrap_or(&id)) {
                places.blocks.push((lines, row));
            }
        }
        places
    }

    /// The text line on which a comment on the Line at `row` goes.
    pub fn head(&self, row: usize) -> Option<usize> {
        self.heads.get(row).copied()
    }

    /// The Line that a text line belongs to.
    pub fn row_at(&self, text_line: usize) -> Option<usize> {
        let holds = |(lines, _): &&(Range<usize>, usize)| lines.contains(&text_line);
        self.blocks.iter().find(holds).map(|(_, row)| *row)
    }

    /// The Line in `later` that has the same id as the one at `text_line` here.
    pub fn same_line_in(&self, later: &Self, text_line: usize) -> Option<usize> {
        later.row_of(self.ids.get(self.row_at(text_line)?)?)
    }

    fn row_of(&self, id: &HssId) -> Option<usize> {
        self.ids.iter().position(|known| known == id)
    }
}

fn group_of(block: &HssBlock) -> Option<&HssId> {
    match block {
        HssBlock::Line(line) => line.group.as_ref(),
        HssBlock::Karaoke(song) => song.group.as_ref(),
        _ => None,
    }
}

/// The newer side's text line `new` as sites name it: with its place on the older side, unless
/// the line changed. Both sides count from 1.
pub fn text_line_after(hunks: &[TextHunk], new: usize) -> TextLine {
    let mut shift = 0;
    for hunk in hunks.iter().take_while(|hunk| hunk.new.start <= new) {
        if hunk.new.contains(&new) {
            return TextLine {
                old: None,
                new: number(new),
            };
        }
        shift = hunk.old.end as isize - hunk.new.end as isize;
    }
    TextLine {
        old: new.checked_add_signed(shift).and_then(number),
        new: number(new),
    }
}

/// How far `line` is from the next change.
pub fn distance_to_change(hunks: &[TextHunk], line: TextLine) -> usize {
    let away = |range: &Range<usize>, at: Option<u32>| {
        let at = at? as usize - 1;
        Some(if at < range.start {
            range.start - at
        } else {
            (at + 1).saturating_sub(range.end)
        })
    };
    let distances = hunks
        .iter()
        .filter_map(|hunk| away(&hunk.new, line.new).or_else(|| away(&hunk.old, line.old)));
    distances.min().unwrap_or(usize::MAX)
}

fn number(line: usize) -> Option<u32> {
    u32::try_from(line + 1).ok()
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::diff_text;

    #[test]
    fn a_comment_goes_to_a_blocks_head_and_any_text_line_of_the_block_leads_back_to_it() {
        let hss = "HikariSub Source 1\nseed: q4m7d2xa\n\n[style Default]\nfont: 72 Arial\n\n\
                   [group g4h2k7ma] Cold open\n\n\
                   @k3m5x2qa 1:02.35 1:04.8\nstyle: Default\n> One\n\n\
                   # About the next one\n@p7d4n2ce 1:05.1 1:07.92\nstyle: Default\n\
                   group: g4h2k7ma\n> Two\n\n\
                   [note n7c4k2pd]\nline: k3m5x2qa\nkind: review\n> Check this\n\n\
                   [change c3p6m2qa]\nsource: p7d4n2ce\nby: t5k2m7qa\nremoved\n";
        let places = LinePlaces::read(hss.as_bytes(), "01.HSS");
        assert_eq!((places.head(0), places.head(1)), (Some(8), Some(13)));
        let rows = [1, 4, 6, 10, 12, 16, 21, 26].map(|line| places.row_at(line));
        let (one, two) = (Some(0), Some(1));
        assert_eq!(rows, [None, None, two, one, two, two, one, two]);
        let later = hss.replace("k3m5x2qa", "x2b6t7mq");
        let later = later.replace("[group g4h2k7ma] Cold open\n\n", "");
        let later = LinePlaces::read(later.as_bytes(), "01.hss");
        assert_eq!(places.same_line_in(&later, 16), two);
        assert_eq!(places.same_line_in(&later, 10), None);

        let ass = "[Script Info]\n; note\n\n[Events]\nFormat: Layer, Start, End, Style, Name, \
                   MarginL, MarginR, MarginV, Effect, Text\n\
                   Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,One\n; between\n\
                   Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,Two\n";
        let places = LinePlaces::read(ass.as_bytes(), "01.ass");
        assert_eq!((places.head(0), places.head(1)), (Some(5), Some(7)));
        assert_eq!((places.row_at(7), places.row_at(6)), (Some(1), None));
    }

    #[test]
    fn unchanged_text_lines_are_named_on_both_sides_and_changed_ones_only_on_the_new_one() {
        let (old, new) = ("a\nb\nc\nd\ne\n", "a\nB\nB2\nc\ne\n");
        let hunks = diff_text(old.as_bytes(), new.as_bytes());
        let lines: Vec<_> = (0..5).map(|line| text_line_after(&hunks, line)).collect();
        let named: Vec<_> = lines.iter().map(|line| (line.old, line.new)).collect();
        assert_eq!(
            named,
            [
                (Some(1), Some(1)),
                (None, Some(2)),
                (None, Some(3)),
                (Some(3), Some(4)),
                (Some(5), Some(5))
            ]
        );
        let away = lines.iter().map(|line| distance_to_change(&hunks, *line));
        assert_eq!(away.collect::<Vec<_>>(), [1, 0, 0, 1, 1]);
    }
}
