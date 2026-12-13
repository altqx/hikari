use hikari_document::{DocumentId, SubtitleDocument};
use hikari_seams::{
    EditorField, ProblemFix as SeamFix, ProblemMarker, ProblemMarkersStore,
    ProblemSeverity as SeamSeverity,
};
use hikari_subtitle::{LineId, Record};
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::HashSet;

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProblemField {
    #[default]
    Text,
    Translation,
    Style,
    Actor,
    Effect,
    Timing,
}

impl ProblemField {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Text => "text",
            Self::Translation => "translation",
            Self::Style => "style",
            Self::Actor => "actor",
            Self::Effect => "effect",
            Self::Timing => "timing",
        }
    }

    fn to_editor_field(self) -> EditorField {
        match self {
            Self::Text => EditorField::Text,
            Self::Translation => EditorField::Translation,
            Self::Style => EditorField::Style,
            Self::Actor => EditorField::Actor,
            Self::Effect => EditorField::Effect,
            Self::Timing => EditorField::Start,
        }
    }
}

#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum ProblemSeverity {
    Hint,
    Info,
    #[default]
    Warning,
    Error,
}

impl ProblemSeverity {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Hint => "hint",
            Self::Info => "info",
            Self::Warning => "warning",
            Self::Error => "error",
        }
    }

    fn to_seam(self) -> SeamSeverity {
        match self {
            Self::Hint => SeamSeverity::Hint,
            Self::Info => SeamSeverity::Info,
            Self::Warning => SeamSeverity::Warning,
            Self::Error => SeamSeverity::Error,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProblemEdit {
    pub from: usize,
    pub to: usize,
    pub insert: String,
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProblemFix {
    pub title: String,
    pub edits: Vec<ProblemEdit>,
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Problem {
    pub line: LineId,
    pub field: ProblemField,
    pub from: Option<usize>,
    pub to: Option<usize>,
    pub severity: ProblemSeverity,
    pub message: String,
    pub code: String,
    pub fixes: Vec<ProblemFix>,
    pub against: Vec<u8>,
}

#[derive(Clone, Debug)]
struct StoredBatch {
    source_id: String,
    source_key: String,
    source_label: String,
    document_id: u64,
    group: String,
    checked_revision: Option<u64>,
    sorted: bool,
    ids: Vec<u64>,
    rows: Vec<usize>,
    problems: Vec<Problem>,
    stale: Vec<bool>,
    hints: Vec<(u32, u32)>,
}

#[derive(Clone, Debug)]
pub struct StoredProblemRef<'a> {
    pub line: LineId,
    pub field: ProblemField,
    pub against: &'a [u8],
    pub stale: bool,
    pub fixes: &'a [ProblemFix],
}

#[derive(Clone, Debug, Default)]
pub struct ProblemFilter {
    pub lines: Option<HashSet<LineId>>,
    pub severity: Option<ProblemSeverity>,
    pub source: Option<String>,
    pub group: Option<String>,
    pub include_stale: bool,
}

#[derive(Clone, Debug, Serialize)]
pub struct ListedProblem<'a> {
    pub id: u64,
    pub line: u64,
    pub field: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub to: Option<usize>,
    pub severity: &'static str,
    pub message: &'a str,
    pub code: &'a str,
    pub source_id: &'a str,
    pub source: &'a str,
    pub group: &'a str,
    pub stale: bool,
}

/// Source- and group-namespaced diagnostic store for API `problems.set/clear/list`,
/// with O(N) staleness refresh and direct sync into `hikari_seams::ProblemMarkersStore`.
#[derive(Default)]
pub struct ProblemStore {
    batches: Vec<StoredBatch>,
    next_id: u64,
    generation: u64,
}

#[derive(Clone, Copy, Debug, Default)]
pub struct ProblemQuery<'a> {
    pub severity: Option<ProblemSeverity>,
    pub source: Option<&'a str>,
    pub group: Option<&'a str>,
    pub include_stale: bool,
}

impl ProblemStore {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn set(
        &mut self,
        source_id: impl Into<String>,
        source_key: impl Into<String>,
        source_label: impl Into<String>,
        document_id: u64,
        group: impl Into<String>,
        problems: Vec<Problem>,
    ) {
        let rows: Vec<usize> = problems.iter().map(|p| p.line.0 as usize).collect();
        self.set_with_rows(
            source_id,
            source_key,
            source_label,
            document_id,
            group,
            problems,
            rows,
            None,
        );
    }

    #[allow(clippy::too_many_arguments)]
    pub fn set_with_rows(
        &mut self,
        source_id: impl Into<String>,
        source_key: impl Into<String>,
        source_label: impl Into<String>,
        document_id: u64,
        group: impl Into<String>,
        problems: Vec<Problem>,
        rows: Vec<usize>,
        checked_revision: Option<u64>,
    ) {
        let source_id = source_id.into();
        let group = group.into();
        let len = problems.len();
        let stale = vec![false; len];
        let hints = vec![(u32::MAX, u32::MAX); len];
        let mut ids = Vec::with_capacity(len);
        for _ in 0..len {
            self.next_id += 1;
            ids.push(self.next_id);
        }
        let sorted = rows
            .iter()
            .zip(problems.iter())
            .collect::<Vec<_>>()
            .windows(2)
            .all(|w| (w[0].0, w[0].1.from.unwrap_or(0)) <= (w[1].0, w[1].1.from.unwrap_or(0)));
        let batch = StoredBatch {
            source_id,
            source_key: source_key.into(),
            source_label: source_label.into(),
            document_id,
            group,
            checked_revision,
            sorted,
            ids,
            rows,
            problems,
            stale,
            hints,
        };
        if let Some(existing) = self.batches.iter_mut().find(|b| {
            b.source_id == batch.source_id
                && b.document_id == batch.document_id
                && b.group == batch.group
        }) {
            *existing = batch;
        } else {
            self.batches.push(batch);
        }
        self.generation += 1;
    }

    pub fn find_by_id(&self, document_id: u64, problem_id: &str) -> Option<StoredProblemRef<'_>> {
        let num = problem_id.strip_prefix('p')?.parse::<u64>().ok()?;
        for batch in &self.batches {
            if batch.document_id != document_id {
                continue;
            }
            if let Some(idx) = batch.ids.iter().position(|&id| id == num) {
                let prob = &batch.problems[idx];
                return Some(StoredProblemRef {
                    line: prob.line,
                    field: prob.field,
                    against: &prob.against,
                    stale: batch.stale[idx],
                    fixes: &prob.fixes,
                });
            }
        }
        None
    }

    pub fn clear(
        &mut self,
        source_id: &str,
        document_id: Option<u64>,
        group: Option<&str>,
    ) -> usize {
        let mut removed = 0;
        self.batches.retain(|batch| {
            if batch.source_id != source_id {
                return true;
            }
            if let Some(d) = document_id
                && batch.document_id != d
            {
                return true;
            }
            if let Some(g) = group
                && batch.group != g
            {
                return true;
            }
            removed += batch.problems.len();
            false
        });
        if removed > 0 {
            self.generation += 1;
        }
        removed
    }

    pub fn count_for_doc(&self, document_id: u64) -> usize {
        self.batches
            .iter()
            .filter(|b| b.document_id == document_id)
            .map(|b| b.problems.len())
            .sum()
    }

    pub fn refresh(&mut self, document_id: DocumentId, doc: &SubtitleDocument) -> Vec<String> {
        let mut changed_sources = Vec::new();
        let sections = &doc.parts().sections;
        for batch in &mut self.batches {
            if batch.document_id != document_id.0 {
                continue;
            }
            let mut batch_changed = false;
            for ((prob, stale_flag), hint) in batch
                .problems
                .iter()
                .zip(batch.stale.iter_mut())
                .zip(batch.hints.iter_mut())
            {
                let mut found_line = None;
                if hint.0 != u32::MAX
                    && let Some(sec) = sections.get(hint.0 as usize)
                    && let Some(Record::Line(line)) = sec.records.get(hint.1 as usize)
                    && line.id == prob.line
                {
                    found_line = Some(line);
                }
                let line_opt = match found_line {
                    Some(l) => Some(l),
                    None => {
                        let found = doc.line(prob.line);
                        if found.is_some()
                            && let Some(row_pos) =
                                find_section_record(sections, doc.row(prob.line), prob.line)
                        {
                            *hint = row_pos;
                        }
                        found
                    }
                };
                let now_stale = match line_opt {
                    Some(line) => {
                        !prob.against.is_empty() && line.text.as_slice() != prob.against.as_slice()
                    }
                    None => true,
                };
                if *stale_flag != now_stale {
                    *stale_flag = now_stale;
                    batch_changed = true;
                }
            }
            if batch_changed && !changed_sources.iter().any(|s| s == &batch.source_id) {
                changed_sources.push(batch.source_id.clone());
            }
        }
        if !changed_sources.is_empty() {
            self.generation += 1;
        }
        changed_sources
    }

    pub fn for_each_matching<'a>(
        &'a self,
        document_id: u64,
        query: ProblemQuery<'_>,
        line_ok: impl FnMut(LineId) -> bool,
        visit: impl FnMut(ListedProblem<'a>),
    ) {
        self.for_each_matching_in_doc(document_id, None, None, query, line_ok, visit);
    }

    pub fn for_each_matching_in_doc<'a>(
        &'a self,
        document_id: u64,
        doc: Option<&SubtitleDocument>,
        doc_revision: Option<u64>,
        query: ProblemQuery<'_>,
        mut line_ok: impl FnMut(LineId) -> bool,
        mut visit: impl FnMut(ListedProblem<'a>),
    ) {
        let matching_batches: Vec<usize> = self
            .batches
            .iter()
            .enumerate()
            .filter(|(_, batch)| {
                if batch.document_id != document_id {
                    return false;
                }
                if let Some(src) = query.source {
                    let stripped = batch
                        .source_id
                        .strip_prefix("plugin:")
                        .unwrap_or(&batch.source_id);
                    if batch.source_key != src && batch.source_id != src && stripped != src {
                        return false;
                    }
                }
                if let Some(grp) = query.group
                    && batch.group != grp
                {
                    return false;
                }
                true
            })
            .map(|(idx, _)| idx)
            .collect();

        let single_sorted = matching_batches.len() == 1 && self.batches[matching_batches[0]].sorted;
        if single_sorted {
            let batch = &self.batches[matching_batches[0]];
            let need_live_check = doc.is_some()
                && batch
                    .checked_revision
                    .is_some_and(|r| Some(r) != doc_revision);
            let source_id = batch
                .source_id
                .strip_prefix("plugin:")
                .unwrap_or(&batch.source_id);
            for (idx, prob) in batch.problems.iter().enumerate() {
                if let Some(sev) = query.severity
                    && prob.severity < sev
                {
                    continue;
                }
                if !line_ok(prob.line) {
                    continue;
                }
                let mut stale = batch.stale[idx];
                if !stale
                    && need_live_check
                    && let Some(d) = doc
                {
                    stale = is_problem_stale(prob, d);
                }
                if stale && !query.include_stale {
                    continue;
                }
                visit(ListedProblem {
                    id: batch.ids[idx],
                    line: prob.line.0,
                    field: prob.field.as_str(),
                    from: prob.from,
                    to: prob.to,
                    severity: prob.severity.as_str(),
                    message: &prob.message,
                    code: &prob.code,
                    source_id,
                    source: &batch.source_label,
                    group: &batch.group,
                    stale,
                });
            }
            return;
        }

        let mut matched: Vec<(usize, usize, usize, usize, bool)> = Vec::new();
        for batch_idx in matching_batches {
            let batch = &self.batches[batch_idx];
            let need_live_check = doc.is_some()
                && batch
                    .checked_revision
                    .is_some_and(|r| Some(r) != doc_revision);
            for (item_idx, prob) in batch.problems.iter().enumerate() {
                if let Some(sev) = query.severity
                    && prob.severity < sev
                {
                    continue;
                }
                if !line_ok(prob.line) {
                    continue;
                }
                let mut stale = batch.stale[item_idx];
                if !stale
                    && need_live_check
                    && let Some(d) = doc
                {
                    stale = is_problem_stale(prob, d);
                }
                if stale && !query.include_stale {
                    continue;
                }
                let row = doc.and_then(|d| d.row(prob.line)).unwrap_or_else(|| {
                    batch
                        .rows
                        .get(item_idx)
                        .copied()
                        .unwrap_or(prob.line.0 as usize)
                });
                matched.push((row, prob.from.unwrap_or(0), batch_idx, item_idx, stale));
            }
        }
        matched
            .sort_by_key(|&(row, from, batch_idx, item_idx, _)| (row, from, batch_idx, item_idx));
        for (_, _, batch_idx, item_idx, stale) in matched {
            let batch = &self.batches[batch_idx];
            let prob = &batch.problems[item_idx];
            let source_id = batch
                .source_id
                .strip_prefix("plugin:")
                .unwrap_or(&batch.source_id);
            visit(ListedProblem {
                id: batch.ids[item_idx],
                line: prob.line.0,
                field: prob.field.as_str(),
                from: prob.from,
                to: prob.to,
                severity: prob.severity.as_str(),
                message: &prob.message,
                code: &prob.code,
                source_id,
                source: &batch.source_label,
                group: &batch.group,
                stale,
            });
        }
    }

    pub fn list(&self, document_id: u64, filter: &ProblemFilter) -> Vec<ListedProblem<'_>> {
        let mut out = Vec::new();
        self.for_each_matching(
            document_id,
            ProblemQuery {
                severity: filter.severity,
                source: filter.source.as_deref(),
                group: filter.group.as_deref(),
                include_stale: filter.include_stale,
            },
            |lid| filter.lines.as_ref().is_none_or(|s| s.contains(&lid)),
            |item| out.push(item),
        );
        out
    }

    /// Publishes all non-stale problems for `document_id` into the shared L0 `ProblemMarkersStore`
    /// under source-namespaced keys (`plugin:<source_id>/<group>`).
    pub fn sync_to_seams(
        &self,
        document_id: u64,
        document_revision: u64,
        store: &mut ProblemMarkersStore,
    ) {
        for batch in &self.batches {
            if batch.document_id != document_id {
                continue;
            }
            let source_name = format!("{}/{}", batch.source_id, batch.group);
            let markers: Vec<ProblemMarker> = batch
                .problems
                .iter()
                .zip(batch.stale.iter())
                .filter(|(_, stale)| !**stale)
                .map(|(p, _)| ProblemMarker {
                    line: p.line,
                    field: p.field.to_editor_field(),
                    byte_range: p.from.zip(p.to).map(|(a, b)| a..b),
                    severity: p.severity.to_seam(),
                    code: Cow::Owned(p.code.clone()),
                    message_ftl: Cow::Borrowed(""),
                    fallback_text: p.message.clone(),
                    fixes: p
                        .fixes
                        .iter()
                        .map(|f| SeamFix {
                            label: f.title.clone(),
                            replacement: f
                                .edits
                                .first()
                                .map(|e| e.insert.clone())
                                .unwrap_or_default(),
                        })
                        .collect(),
                })
                .collect();
            store.replace_source(Cow::Owned(source_name), markers, document_revision);
        }
    }
}

fn is_problem_stale(prob: &Problem, doc: &SubtitleDocument) -> bool {
    let Some(line) = doc.line(prob.line) else {
        return true;
    };
    if prob.against.is_empty() {
        return false;
    }
    let current = match prob.field {
        ProblemField::Translation => line.translation.as_slice(),
        _ => line.text.as_slice(),
    };
    current != prob.against.as_slice()
}

fn find_section_record(
    sections: &hikari_subtitle::Sections<hikari_subtitle::SharedLine>,
    row_hint: Option<usize>,
    target: LineId,
) -> Option<(u32, u32)> {
    if let Some(row) = row_hint {
        for (s, sec) in sections.iter().enumerate() {
            if sec.kind == hikari_subtitle::SectionKind::Events {
                for cand in [row, row + 1] {
                    if let Some(Record::Line(line)) = sec.records.get(cand)
                        && line.id == target
                    {
                        return Some((s as u32, cand as u32));
                    }
                }
            }
        }
    }
    for (s, sec) in sections.iter().enumerate() {
        if sec.kind == hikari_subtitle::SectionKind::Events {
            for (r, rec) in sec.records.iter().enumerate() {
                if let Record::Line(line) = rec
                    && line.id == target
                {
                    return Some((s as u32, r as u32));
                }
            }
        }
    }
    None
}
