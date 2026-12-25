use std::borrow::Cow;
use std::collections::BTreeMap;

use hikari_document::SubtitleDocument;
use hikari_seams::{
    EditorField, ProblemFix as SeamProblemFix, ProblemMarker, ProblemMarkersStore,
    ProblemSeverity as SeamProblemSeverity,
};
use hikari_subtitle::{Line, LineId, Record, SectionKind};

use crate::qc_notes::{QcNote, document_qc_notes, qc_note_line};

const ID_PREFIX: &str = "p";
const QC_KEY_PREFIX: &[u8] = b"Hikari QC ";

/// Maximum number of problems one owner may hold on a single document.
pub const MOST_PROBLEMS_PER_DOCUMENT: usize = 20_000;

/// Built-in source identifier used for open QC note changes.
pub const QC_SOURCE: &str = "qc";

/// Severity of a diagnostic problem (worst first).
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, PartialOrd, Ord, Hash)]
pub enum ProblemSeverity {
    #[default]
    Error,
    Warning,
    Info,
    Hint,
}

impl From<ProblemSeverity> for SeamProblemSeverity {
    fn from(severity: ProblemSeverity) -> Self {
        match severity {
            ProblemSeverity::Error => Self::Error,
            ProblemSeverity::Warning => Self::Warning,
            ProblemSeverity::Info => Self::Info,
            ProblemSeverity::Hint => Self::Hint,
        }
    }
}

/// Which line text field a problem targets.
#[derive(Clone, Copy, Debug, Default, PartialEq, Eq, Hash)]
pub enum ProblemField {
    #[default]
    Text,
    Translation,
}

impl From<ProblemField> for EditorField {
    fn from(field: ProblemField) -> Self {
        match field {
            ProblemField::Text => Self::Text,
            ProblemField::Translation => Self::Translation,
        }
    }
}

/// A single UTF-16 offset replacement inside the field text a problem was set against.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProblemEdit {
    pub from: usize,
    pub to: usize,
    pub insert: String,
}

/// A named quick-fix action made of one or more UTF-16 edits.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
pub struct ProblemFix {
    pub title: String,
    pub edits: Vec<ProblemEdit>,
}

/// Diagnostic problem attached to a line and field; dropped automatically if the field text changes.
#[derive(Clone, Debug, Default, PartialEq, Eq)]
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

/// A stored problem with its assigned id, source, and set key.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct HeldProblem {
    pub id: String,
    pub source: String,
    pub set: String,
    pub problem: Problem,
}

/// Returns the bytes of `line` inspected by `field`.
pub fn problem_field_text(line: &Line, field: ProblemField) -> &[u8] {
    match field {
        ProblemField::Text => &line.text,
        ProblemField::Translation => line.translation(),
    }
}

fn open_notes(document: &SubtitleDocument) -> Vec<QcNote> {
    let mut notes = document_qc_notes(document);
    notes.retain(|note| !note.done);
    notes
}

fn raw_qc_properties(document: &SubtitleDocument) -> Vec<(Vec<u8>, Vec<u8>)> {
    let mut out = Vec::new();
    for section in document.parts().sections.iter() {
        if section.kind != SectionKind::ScriptInfo {
            continue;
        }
        for record in section.records.iter() {
            if let Record::Property(property) = record
                && property.key.starts_with(QC_KEY_PREFIX)
            {
                out.push((property.key.clone(), property.value.clone()));
            }
        }
    }
    out
}

fn utf16_offset_to_utf8(bytes: &[u8], utf16: usize) -> Option<usize> {
    let text = std::str::from_utf8(bytes).ok()?;
    let mut units = 0usize;
    if utf16 == 0 {
        return Some(0);
    }
    for (byte_idx, ch) in text.char_indices() {
        if units == utf16 {
            return Some(byte_idx);
        }
        units += ch.len_utf16();
        if units > utf16 {
            return Some(byte_idx);
        }
    }
    (units == utf16).then_some(text.len())
}

struct SourceBucket {
    owner: String,
    name: String,
    documents: BTreeMap<u64, BTreeMap<String, Vec<HeldProblem>>>,
}

type Observer = Box<dyn Fn(u64, Vec<String>) + Send + Sync>;
type QcPropertyList = Vec<(Vec<u8>, Vec<u8>)>;

/// Non-persistent store of diagnostic problems grouped by owner, source, document, and set.
#[derive(Default)]
pub struct Problems {
    sources: BTreeMap<String, SourceBucket>,
    open_notes: BTreeMap<u64, Vec<QcNote>>,
    qc_properties: BTreeMap<u64, QcPropertyList>,
    next_id: u64,
    generation: u64,
    observer: Option<Observer>,
}

impl Problems {
    pub fn new() -> Self {
        Self {
            sources: BTreeMap::new(),
            open_notes: BTreeMap::new(),
            qc_properties: BTreeMap::new(),
            next_id: 1,
            generation: 0,
            observer: None,
        }
    }

    /// A number that changes with every change to the held problems.
    pub fn generation(&self) -> u64 {
        self.generation
    }

    pub fn set_observer(&mut self, observer: impl Fn(u64, Vec<String>) + Send + Sync + 'static) {
        self.observer = Some(Box::new(observer));
    }

    /// Replaces `source`'s problems under `(document, set)`; returns false if `owner` would exceed [`MOST_PROBLEMS_PER_DOCUMENT`].
    pub fn set(
        &mut self,
        owner: &str,
        source: &str,
        name: &str,
        document: u64,
        set: &str,
        problems: Vec<Problem>,
    ) -> bool {
        if self.held_count(owner, document, source, set) + problems.len()
            > MOST_PROBLEMS_PER_DOCUMENT
        {
            return false;
        }
        let had = self
            .sources
            .get(source)
            .and_then(|bucket| bucket.documents.get(&document))
            .is_some_and(|sets| sets.contains_key(set));
        if problems.is_empty() {
            if had {
                self.clear(source, Some(document), Some(set));
            }
            return true;
        }
        if self.next_id == 0 {
            self.next_id = 1;
        }
        self.generation += 1;
        let bucket = self
            .sources
            .entry(source.to_owned())
            .or_insert_with(|| SourceBucket {
                owner: owner.to_owned(),
                name: name.to_owned(),
                documents: BTreeMap::new(),
            });
        bucket.owner = owner.to_owned();
        bucket.name = name.to_owned();
        let list = bucket
            .documents
            .entry(document)
            .or_default()
            .entry(set.to_owned())
            .or_default();
        list.clear();
        list.reserve(problems.len());
        for problem in problems {
            let id = format!("{ID_PREFIX}{}", self.next_id);
            self.next_id += 1;
            list.push(HeldProblem {
                id,
                source: source.to_owned(),
                set: set.to_owned(),
                problem,
            });
        }
        self.notify(document, vec![source.to_owned()]);
        true
    }

    /// Clears `source`'s problems for matching `document`/`set` filters; returns how many were removed.
    pub fn clear(&mut self, source: &str, document: Option<u64>, set: Option<&str>) -> usize {
        let Some(bucket) = self.sources.get_mut(source) else {
            return 0;
        };
        let mut cleared = 0usize;
        let mut touched = Vec::new();
        bucket.documents.retain(|&doc_id, sets| {
            if document.is_some_and(|wanted| wanted != doc_id) {
                return true;
            }
            let mut here = 0usize;
            sets.retain(|set_name, list| {
                if set.is_some_and(|wanted| wanted != set_name) {
                    return true;
                }
                here += list.len();
                false
            });
            if here > 0 {
                touched.push(doc_id);
            }
            cleared += here;
            !sets.is_empty()
        });
        if bucket.documents.is_empty() {
            self.sources.remove(source);
        }
        self.generation += 1;
        for doc_id in touched {
            self.notify(doc_id, vec![source.to_owned()]);
        }
        cleared
    }

    /// Removes every source owned by `owner` and notifies each affected document once.
    pub fn clear_owner(&mut self, owner: &str) {
        self.generation += 1;
        let mut touched: BTreeMap<u64, Vec<String>> = BTreeMap::new();
        self.sources.retain(|source, bucket| {
            if bucket.owner != owner {
                return true;
            }
            for &doc_id in bucket.documents.keys() {
                touched.entry(doc_id).or_default().push(source.clone());
            }
            false
        });
        for (doc_id, sources) in touched {
            self.notify(doc_id, sources);
        }
    }

    /// Drops state for every document not listed in `open`.
    pub fn keep_only(&mut self, open: &[u64]) {
        self.generation += 1;
        self.sources.retain(|_, bucket| {
            bucket.documents.retain(|doc_id, _| open.contains(doc_id));
            !bucket.documents.is_empty()
        });
        self.open_notes.retain(|doc_id, _| open.contains(doc_id));
        self.qc_properties.retain(|doc_id, _| open.contains(doc_id));
    }

    /// Drops stale problems whose line disappeared or whose field text changed, and tracks open QC note changes.
    pub fn refresh(&mut self, document_id: u64, document: &SubtitleDocument) {
        self.generation += 1;
        let mut sources = Vec::new();
        self.sources.retain(|source, bucket| {
            let Some(sets) = bucket.documents.get_mut(&document_id) else {
                return true;
            };
            let mut dropped = false;
            sets.retain(|_, list| {
                let before = list.len();
                list.retain(|held| {
                    document.line(held.problem.line).is_some_and(|line| {
                        problem_field_text(line, held.problem.field)
                            == held.problem.against.as_slice()
                    })
                });
                dropped |= list.len() != before;
                !list.is_empty()
            });
            if dropped {
                sources.push(source.clone());
            }
            if sets.is_empty() {
                bucket.documents.remove(&document_id);
            }
            !bucket.documents.is_empty()
        });

        let raw = raw_qc_properties(document);
        let unchanged = self
            .qc_properties
            .get(&document_id)
            .is_some_and(|cached| cached == &raw);
        if !unchanged {
            self.qc_properties.insert(document_id, raw);
            let notes = open_notes(document);
            let seen = self.open_notes.entry(document_id).or_default();
            if *seen != notes {
                *seen = notes;
                sources.push(QC_SOURCE.to_owned());
            }
        }
        if !sources.is_empty() {
            self.notify(document_id, sources);
        }
    }

    /// Returns every held problem for `document` in source, set, insertion order.
    pub fn of(&self, document: u64) -> Vec<HeldProblem> {
        let mut out = Vec::new();
        self.for_each(document, |problem, _| out.push(problem.clone()));
        out
    }

    /// Visits every held problem for `document` without copying, passing the problem and source display name.
    pub fn for_each(&self, document: u64, mut visit: impl FnMut(&HeldProblem, &str)) {
        for bucket in self.sources.values() {
            let Some(sets) = bucket.documents.get(&document) else {
                continue;
            };
            for list in sets.values() {
                for held in list {
                    visit(held, &bucket.name);
                }
            }
        }
    }

    /// Looks up a held problem by id within `document`.
    pub fn find(&self, document: u64, id: &str) -> Option<&HeldProblem> {
        for bucket in self.sources.values() {
            let Some(sets) = bucket.documents.get(&document) else {
                continue;
            };
            for list in sets.values() {
                if let Some(found) = list.iter().find(|held| held.id == id) {
                    return Some(found);
                }
            }
        }
        None
    }

    /// Whether `id` was issued by this store (even if the problem was later cleared or refreshed away).
    pub fn gave(&self, id: &str) -> bool {
        let Some(rest) = id.strip_prefix(ID_PREFIX) else {
            return false;
        };
        if rest.is_empty() || !rest.bytes().all(|b| b.is_ascii_digit()) {
            return false;
        }
        let Ok(serial) = rest.parse::<u64>() else {
            return false;
        };
        serial > 0 && serial < self.next_id
    }

    /// Display name of `source`, or empty if `source` holds no problems.
    pub fn name(&self, source: &str) -> &str {
        self.sources
            .get(source)
            .map_or("", |bucket| bucket.name.as_str())
    }

    /// Projects active problems and open QC notes for `document_id` into `store`.
    pub fn project_into(
        &self,
        document_id: u64,
        document: &SubtitleDocument,
        document_revision: u64,
        store: &mut ProblemMarkersStore,
    ) {
        let mut by_source: BTreeMap<String, Vec<ProblemMarker>> = BTreeMap::new();
        for (source, bucket) in &self.sources {
            let Some(sets) = bucket.documents.get(&document_id) else {
                continue;
            };
            let entry = by_source.entry(source.clone()).or_default();
            for list in sets.values() {
                for held in list {
                    let p = &held.problem;
                    let byte_range = match (p.from, p.to) {
                        (Some(from), Some(to)) => utf16_offset_to_utf8(&p.against, from)
                            .zip(utf16_offset_to_utf8(&p.against, to))
                            .map(|(a, b)| a..b),
                        _ => None,
                    };
                    let fixes = p
                        .fixes
                        .iter()
                        .map(|fix| SeamProblemFix {
                            label: fix.title.clone(),
                            replacement: fix
                                .edits
                                .first()
                                .map(|e| e.insert.clone())
                                .unwrap_or_default(),
                        })
                        .collect();
                    entry.push(ProblemMarker {
                        line: p.line,
                        field: p.field.into(),
                        byte_range,
                        severity: p.severity.into(),
                        code: Cow::Owned(p.code.clone()),
                        message_ftl: Cow::Borrowed("problems-external"),
                        fallback_text: p.message.clone(),
                        source_name: None,
                        fixes,
                    });
                }
            }
        }
        for (source, markers) in by_source {
            store.replace_source(source, markers, document_revision);
        }
        let open = self
            .open_notes
            .get(&document_id)
            .cloned()
            .unwrap_or_else(|| open_notes(document));
        if open.is_empty() {
            store.clear_source(QC_SOURCE, document_revision);
        } else {
            let lines: Vec<&Line> = document.lines().map(|l| &**l).collect();
            let markers = open
                .into_iter()
                .filter_map(|note| {
                    let line = qc_note_line(lines.iter().copied(), note.ms)?;
                    Some(ProblemMarker {
                        line,
                        field: EditorField::Text,
                        byte_range: None,
                        severity: SeamProblemSeverity::Warning,
                        code: Cow::Borrowed(QC_SOURCE),
                        message_ftl: Cow::Borrowed("problems-qc-note"),
                        fallback_text: String::from_utf8_lossy(&note.text).into_owned(),
                        source_name: None,
                        fixes: Vec::new(),
                    })
                })
                .collect();
            store.replace_source(QC_SOURCE, markers, document_revision);
        }
    }

    fn held_count(&self, owner: &str, document: u64, source: &str, set: &str) -> usize {
        let mut count = 0usize;
        for (id, bucket) in &self.sources {
            if bucket.owner != owner {
                continue;
            }
            let Some(sets) = bucket.documents.get(&document) else {
                continue;
            };
            for (name, list) in sets {
                if id != source || name != set {
                    count += list.len();
                }
            }
        }
        count
    }

    fn notify(&self, document: u64, sources: Vec<String>) {
        if let Some(observer) = &self.observer {
            observer(document, sources);
        }
    }
}
