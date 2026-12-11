use hikari_document::{DocumentId, SubtitleDocument};
use hikari_seams::{
    EditorField, ProblemFix as SeamFix, ProblemMarker, ProblemMarkersStore,
    ProblemSeverity as SeamSeverity,
};
use hikari_subtitle::LineId;
use serde::{Deserialize, Serialize};
use std::borrow::Cow;
use std::collections::{BTreeMap, HashSet};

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
    Info,
    #[default]
    Warning,
    Error,
}

impl ProblemSeverity {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Info => "info",
            Self::Warning => "warning",
            Self::Error => "error",
        }
    }

    fn to_seam(self) -> SeamSeverity {
        match self {
            Self::Info => SeamSeverity::Info,
            Self::Warning => SeamSeverity::Warning,
            Self::Error => SeamSeverity::Error,
        }
    }
}

#[derive(Clone, Debug, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProblemFix {
    pub label: String,
    pub replacement: String,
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
    problems: Vec<Problem>,
    stale: Vec<bool>,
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
    pub line: u64,
    pub field: &'static str,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub from: Option<usize>,
    #[serde(skip_serializing_if = "Option::is_none")]
    pub to: Option<usize>,
    pub severity: &'static str,
    pub message: &'a str,
    pub code: &'a str,
    pub source: &'a str,
    pub group: &'a str,
    pub stale: bool,
}

/// Source- and group-namespaced diagnostic store for API `problems.set/clear/list`,
/// with O(N) staleness refresh and direct sync into `hikari_seams::ProblemMarkersStore`.
#[derive(Default)]
pub struct ProblemStore {
    batches: BTreeMap<(String, u64, String), StoredBatch>,
    generation: u64,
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
        let source_id = source_id.into();
        let group = group.into();
        let stale = vec![false; problems.len()];
        let key = (source_id.clone(), document_id, group.clone());
        self.batches.insert(
            key,
            StoredBatch {
                source_id,
                source_key: source_key.into(),
                source_label: source_label.into(),
                document_id,
                group,
                problems,
                stale,
            },
        );
        self.generation += 1;
    }

    pub fn clear(
        &mut self,
        source_id: &str,
        document_id: Option<u64>,
        group: Option<&str>,
    ) -> usize {
        let mut removed = 0;
        self.batches.retain(|(sid, doc, grp), batch| {
            if sid != source_id {
                return true;
            }
            if let Some(d) = document_id
                && *doc != d
            {
                return true;
            }
            if let Some(g) = group
                && grp != g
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

    pub fn refresh(&mut self, document_id: DocumentId, doc: &SubtitleDocument) -> Vec<String> {
        let mut changed_sources = Vec::new();
        for batch in self.batches.values_mut() {
            if batch.document_id != document_id.0 {
                continue;
            }
            let mut batch_changed = false;
            for (prob, stale_flag) in batch.problems.iter().zip(batch.stale.iter_mut()) {
                let now_stale = match doc.line(prob.line) {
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

    pub fn list(&self, document_id: u64, filter: &ProblemFilter) -> Vec<ListedProblem<'_>> {
        let mut out = Vec::new();
        for batch in self.batches.values() {
            if batch.document_id != document_id {
                continue;
            }
            if let Some(ref src) = filter.source
                && &batch.source_key != src
                && &batch.source_id != src
            {
                continue;
            }
            if let Some(ref grp) = filter.group
                && &batch.group != grp
            {
                continue;
            }
            for (prob, &stale) in batch.problems.iter().zip(batch.stale.iter()) {
                if stale && !filter.include_stale {
                    continue;
                }
                if let Some(sev) = filter.severity
                    && prob.severity != sev
                {
                    continue;
                }
                if let Some(ref lines) = filter.lines
                    && !lines.contains(&prob.line)
                {
                    continue;
                }
                out.push(ListedProblem {
                    line: prob.line.0,
                    field: prob.field.as_str(),
                    from: prob.from,
                    to: prob.to,
                    severity: prob.severity.as_str(),
                    message: &prob.message,
                    code: &prob.code,
                    source: &batch.source_label,
                    group: &batch.group,
                    stale,
                });
            }
        }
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
        for batch in self.batches.values() {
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
                            label: f.label.clone(),
                            replacement: f.replacement.clone(),
                        })
                        .collect(),
                })
                .collect();
            store.replace_source(Cow::Owned(source_name), markers, document_revision);
        }
    }
}
