use crate::diagnostics::{HssDiagnosticKind, HssSeverity, ReadOnlyReason};
use crate::merge::units::{BlockShape, Unit, units};
use crate::merge::{BlockKey, HssMergeRefusal};
use crate::model::{HssBlock, HssDocument};
use crate::parser::parse_hss;
use crate::writer::{encode_block, push_block, push_header, write_canonical_header};
use hikari_subtitle::DocumentTime;
use std::collections::HashMap;

#[derive(Clone)]
pub struct Entry {
    pub shape: BlockShape,
    pub source: String,
    pub canonical: String,
    pub row: Option<usize>,
    pub text_line: usize,
    pub start: Option<DocumentTime>,
    pub rank: u8,
    pub is_karaoke: bool,
}

impl Entry {
    pub fn units(&self) -> Vec<Unit> {
        units(self.shape, &self.canonical)
    }

    pub fn mergeable_with(&self, other: &Self) -> bool {
        self.shape == other.shape
            && self.rank == other.rank
            && self.is_karaoke == other.is_karaoke
            && self.shape != BlockShape::Whole
    }
}

/// One version of a file, by block key.
pub struct Side {
    pub header_source: String,
    pub header: Vec<Unit>,
    pub order: Vec<BlockKey>,
    pub entries: HashMap<BlockKey, Entry>,
}

impl Side {
    pub fn read(bytes: &[u8]) -> Result<Self, HssMergeRefusal> {
        let parsed = parse_hss(bytes);
        for reason in &parsed.document.read_only {
            match reason {
                ReadOnlyReason::HigherVersion(version) => {
                    return Err(HssMergeRefusal::NewerVersion(*version));
                }
                ReadOnlyReason::UnknownRequiredFeature(name) => {
                    return Err(HssMergeRefusal::UnknownRequires(name.clone()));
                }
                _ => {}
            }
        }
        if let Some(error) = parsed
            .diagnostics
            .iter()
            .find(|d| d.severity == HssSeverity::Error)
        {
            return Err(HssMergeRefusal::Errors {
                line: error.pos.line,
                column: error.pos.column,
            });
        }
        if let Some(repeated) = parsed
            .diagnostics
            .iter()
            .find(|d| matches!(d.kind, HssDiagnosticKind::DuplicateId { .. }))
        {
            return Err(HssMergeRefusal::RepeatedBlock {
                line: repeated.pos.line,
            });
        }
        Self::of(&parsed.document)
    }

    fn of(document: &HssDocument) -> Result<Self, HssMergeRefusal> {
        let mut header_source = Vec::new();
        push_header(&mut header_source, document, &document.header);
        let mut header = Vec::new();
        write_canonical_header(&mut header, document.version, &document.header);

        let mut side = Self {
            header_source: text(header_source),
            header: units(BlockShape::Header, &text(header)),
            order: Vec::with_capacity(document.blocks.len()),
            entries: HashMap::with_capacity(document.blocks.len()),
        };
        let mut same_comments: HashMap<Vec<String>, usize> = HashMap::new();
        let (mut row, mut offset, mut text_line) = (0, 0, 1);
        for block in &document.blocks {
            let (span, comments) = match block {
                HssBlock::Comment(c) => (c.span, 0),
                _ => block.meta().map_or((Default::default(), 0), |m| {
                    (m.span, m.leading_comments.len())
                }),
            };
            text_line += document.source[offset..span.offset]
                .iter()
                .filter(|&&byte| byte == b'\n')
                .count();
            offset = span.offset;
            let head_line = text_line + comments;

            let key = match block {
                HssBlock::Comment(c) => {
                    let nth = same_comments.entry(c.lines.clone()).or_default();
                    *nth += 1;
                    BlockKey::Comment {
                        text: c.lines.join("\n"),
                        nth: *nth,
                    }
                }
                _ => BlockKey::of(block),
            };
            let is_row = matches!(block, HssBlock::Line(_) | HssBlock::Karaoke(_));
            let mut source = Vec::new();
            push_block(&mut source, document, block);
            let entry = Entry {
                shape: BlockShape::of(block),
                source: text(source),
                canonical: text(encode_block(block)),
                row: is_row.then_some(row),
                text_line: head_line,
                start: times(block).map(|(start, _)| start),
                rank: block.canonical_order(),
                is_karaoke: matches!(block, HssBlock::Karaoke(_)),
            };
            row += usize::from(is_row);
            if side.entries.insert(key.clone(), entry).is_some() {
                return Err(HssMergeRefusal::RepeatedBlock { line: head_line });
            }
            side.order.push(key);
        }
        Ok(side)
    }

    pub fn stays_before(&self, other: &Self, mine: &BlockKey, theirs: &BlockKey) -> bool {
        let (Some(a), Some(b)) = (self.entries.get(mine), other.entries.get(theirs)) else {
            return true;
        };
        match (a.start, b.start) {
            (Some(a), Some(b)) => a <= b,
            _ => a.rank <= b.rank,
        }
    }
}

pub fn times(block: &HssBlock) -> Option<(DocumentTime, DocumentTime)> {
    match block {
        HssBlock::Line(b) => Some((b.start, b.end)),
        HssBlock::Karaoke(b) => Some((b.start, b.end)),
        _ => None,
    }
}

/// Reads one block on its own, or gives `None` when the text isn't exactly one valid block.
pub fn read_block(text: &str) -> Option<HssBlock> {
    let parsed = parse_hss(format!("HikariSub Source 1\n\n{text}").as_bytes());
    let valid = parsed
        .diagnostics
        .iter()
        .all(|d| d.severity != HssSeverity::Error);
    let mut blocks = parsed.document.blocks;
    (valid && blocks.len() == 1).then(|| blocks.remove(0))
}

pub fn text(bytes: Vec<u8>) -> String {
    String::from_utf8(bytes).expect("a parsed document is UTF-8")
}
