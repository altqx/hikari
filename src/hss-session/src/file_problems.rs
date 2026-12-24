use crate::attachments::MissingFile;
use crate::binding::{HssBinding, IncludeProblem};
use crate::project::OriginKind;
use hikari_document::SubtitleDocument;
use hikari_hss::{HssBlock, HssDiagnostic, HssDiagnosticKind, HssId, HssPosition, HssSeverity};
use hikari_subtitle::LineId;
use std::ops::Range;
use std::sync::Arc;

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileProblemCause {
    Source(HssDiagnosticKind),
    Include(IncludeProblem),
    MissingFile(MissingFile),
}

/// A spot in the text of the file as it was opened.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FilePlace {
    /// Counted from 1.
    pub row: usize,
    /// Counted from 1, in characters.
    pub column: usize,
    /// The bytes of the row that are wrong.
    pub marked: Range<usize>,
    offset: usize,
}

/// Something wrong in the text of a `.hss` file.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileProblem {
    pub severity: HssSeverity,
    pub cause: FileProblemCause,
    /// `None` for a problem of the whole file.
    pub place: Option<FilePlace>,
    /// The Line that the problem names, which may be far from its place.
    pub about: Option<LineId>,
}

/// The Line that is nearest to a place in the file.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum NearestLine {
    At(LineId),
    Before(LineId),
    After(LineId),
}

impl NearestLine {
    pub fn line(self) -> LineId {
        match self {
            Self::At(line) | Self::Before(line) | Self::After(line) => line,
        }
    }
}

/// The problems of a `.hss` file as it was opened, errors first, and the Lines its text became.
#[derive(Debug, Clone)]
pub struct FileProblems {
    list: Vec<FileProblem>,
    lines: Vec<(Range<usize>, LineId)>,
    source: Arc<[u8]>,
    includes: Vec<IncludeProblem>,
    diagnostics: Vec<HssDiagnostic>,
}

impl FileProblems {
    /// `None` for every format but `.hss`.
    pub fn of(document: &SubtitleDocument) -> Option<Self> {
        let binding = HssBinding::of(document)?;
        let list = problems_of(binding);
        let lines = if list.iter().any(|problem| problem.place.is_some()) {
            lines_in_file_order(binding)
        } else {
            Vec::new()
        };
        Some(Self {
            list,
            lines,
            source: Arc::clone(&binding.hss.source),
            includes: binding.include_problems().to_vec(),
            diagnostics: binding.diagnostics().to_vec(),
        })
    }

    /// Whether these are still the problems of `document`.
    pub fn is_of(&self, document: &SubtitleDocument) -> bool {
        HssBinding::of(document).is_some_and(|binding| {
            Arc::ptr_eq(&binding.hss.source, &self.source)
                && binding.include_problems() == self.includes
                && binding.diagnostics() == self.diagnostics
        })
    }

    pub fn list(&self) -> &[FileProblem] {
        &self.list
    }

    /// The Line that the problem names, else the nearest one that `document` still has.
    pub fn nearest_line(
        &self,
        problem: &FileProblem,
        document: &SubtitleDocument,
    ) -> Option<NearestLine> {
        let exists = |line: &LineId| document.line(*line).is_some();
        if let Some(line) = problem.about.filter(exists) {
            return Some(NearestLine::At(line));
        }
        let place = problem.place.as_ref()?.offset;
        let from = self.lines.partition_point(|(span, _)| span.end <= place);
        let (before, after) = self.lines.split_at(from);
        let next = after.iter().find(|(_, line)| exists(line));
        if let Some((span, line)) = next {
            return Some(if span.contains(&place) {
                NearestLine::At(*line)
            } else {
                NearestLine::Before(*line)
            });
        }
        let last = before.iter().rev().map(|(_, line)| *line).find(exists);
        last.map(NearestLine::After)
    }

    /// The file's rows from `reach` above `row` to `reach` below it, each with its number from 1.
    pub fn rows_around(&self, row: usize, reach: usize) -> Vec<(usize, String)> {
        let first = row.saturating_sub(reach).max(1);
        let source = &*self.source;
        source
            .strip_prefix("\u{feff}".as_bytes())
            .unwrap_or(source)
            .split(|byte| *byte == b'\n')
            .enumerate()
            .skip(first - 1)
            .take(row + reach + 1 - first)
            .map(|(index, text)| {
                let text = text.strip_suffix(b"\r").unwrap_or(text);
                (index + 1, String::from_utf8_lossy(text).into_owned())
            })
            .collect()
    }
}

fn problems_of(binding: &HssBinding) -> Vec<FileProblem> {
    let whole_file = |cause| FileProblem {
        severity: HssSeverity::Warning,
        cause,
        place: None,
        about: None,
    };
    let source = binding.diagnostics().iter().map(|found| FileProblem {
        severity: found.severity,
        cause: FileProblemCause::Source(found.kind.clone()),
        place: place_of(&binding.hss.source, found.pos, &found.kind),
        about: match &found.kind {
            HssDiagnosticKind::DuplicateGeneratorForLine { line_id } => {
                binding.line_with_id(line_id)
            }
            _ => None,
        },
    });
    let includes = binding.include_problems().iter().cloned();
    let includes = includes.map(|problem| whole_file(FileProblemCause::Include(problem)));
    let missing = binding.missing_files().iter().cloned();
    let missing = missing.map(|file| whole_file(FileProblemCause::MissingFile(file)));
    let mut list: Vec<FileProblem> = source.chain(includes).chain(missing).collect();
    list.sort_by_key(|problem| {
        let place = problem.place.as_ref().map(|at| (at.row, at.column));
        (problem.severity != HssSeverity::Error, place)
    });
    list
}

fn wrong_text(kind: &HssDiagnosticKind) -> &str {
    match kind {
        HssDiagnosticKind::InvalidId { raw }
        | HssDiagnosticKind::InvalidTime { raw }
        | HssDiagnosticKind::NegativeTimeNotAllowed { raw }
        | HssDiagnosticKind::InvalidNumber { raw, .. }
        | HssDiagnosticKind::InvalidColour { raw, .. }
        | HssDiagnosticKind::InvalidFieldValue { raw, .. } => raw,
        HssDiagnosticKind::UnknownField { key }
        | HssDiagnosticKind::UnknownFlag { flag: key }
        | HssDiagnosticKind::RepeatedKey { key } => key,
        HssDiagnosticKind::DanglingReference { target, .. } => target.as_str(),
        _ => "",
    }
}

/// The row of the block at `pos` whose field names `target`.
fn row_that_names(
    source: &[u8],
    pos: HssPosition,
    field: &str,
    target: &HssId,
) -> Option<HssPosition> {
    let mut offset = pos.byte_offset.saturating_sub(pos.column.max(1) - 1);
    let rows = source.get(offset..)?.split(|byte| *byte == b'\n');
    for (below, row) in rows.enumerate() {
        let text = String::from_utf8_lossy(row);
        if below > 0 && (text.trim().is_empty() || text.starts_with('>')) {
            return None;
        }
        let value = text.strip_prefix(field).and_then(|it| it.strip_prefix(':'));
        if value.is_some_and(|value| value.contains(target.as_str())) {
            return Some(HssPosition {
                line: pos.line + below,
                column: 1,
                byte_offset: offset,
            });
        }
        offset += row.len() + 1;
    }
    None
}

fn place_of(source: &[u8], pos: HssPosition, kind: &HssDiagnosticKind) -> Option<FilePlace> {
    if pos.line == 0 {
        return None;
    }
    let named = match kind {
        HssDiagnosticKind::DanglingReference { field, target } => {
            row_that_names(source, pos, field, target)
        }
        _ => None,
    };
    let pos = named.unwrap_or(pos);
    let wrong = wrong_text(kind);
    let start = pos.byte_offset.saturating_sub(pos.column.max(1) - 1);
    let row = source.get(start..).unwrap_or_default();
    let row = row.split(|byte| *byte == b'\n').next().unwrap_or_default();
    let row = String::from_utf8_lossy(row.strip_suffix(b"\r").unwrap_or(row));
    let from = row.floor_char_boundary(pos.column.max(1) - 1);
    let found = |from: usize| {
        let at = row[from..].rfind(wrong).filter(|_| !wrong.is_empty())?;
        Some(from + at..from + at + wrong.len())
    };
    let marked = found(from)
        .or_else(|| found(0))
        .unwrap_or_else(|| from..row.len());
    Some(FilePlace {
        row: pos.line,
        column: row[..marked.start].chars().count() + 1,
        offset: start + marked.start,
        marked,
    })
}

fn lines_in_file_order(binding: &HssBinding) -> Vec<(Range<usize>, LineId)> {
    let span_of = |block: usize| {
        let span = binding.hss.blocks.get(block).and_then(HssBlock::meta)?.span;
        Some(span.offset..span.offset + span.length)
    };
    let mut lines: Vec<_> = binding
        .origins()
        .filter_map(|(line, origin)| match origin.kind {
            OriginKind::Own { block } | OriginKind::Karaoke { block: Some(block) } => {
                Some((span_of(block)?, line))
            }
            OriginKind::Karaoke { block: None } => None,
            OriginKind::Group { .. } | OriginKind::KaraokePart(_) | OriginKind::Included { .. } => {
                None
            }
        })
        .collect();
    lines.sort_by_key(|(span, line)| (span.start, *line));
    lines
}
