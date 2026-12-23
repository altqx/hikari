use std::collections::BTreeMap;

use hikari_document::DocumentId;
use hikari_seams::MarkColour;
use hikari_subtitle::LineId;

pub const MOST_MARKS_PER_DOCUMENT: usize = 20_000;

#[derive(Clone, Debug, PartialEq, Eq)]
pub struct RowMark {
    pub line: LineId,
    pub colour: MarkColour,
    pub tooltip: String,
}

/// One owner's mark on one Line, as the Grid shows it.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct ShownMark<'a> {
    pub owner: &'a str,
    pub label: &'a str,
    pub mark: &'a RowMark,
}

#[derive(Default)]
struct Owned {
    label: String,
    documents: BTreeMap<u64, BTreeMap<u64, RowMark>>,
}

/// Grid row marks that plugins set, by owner and Document; never saved.
#[derive(Default)]
pub struct RowMarks {
    owners: BTreeMap<String, Owned>,
    changed: Vec<DocumentId>,
}

impl RowMarks {
    pub fn new() -> Self {
        Self::default()
    }

    /// Replaces the owner's marks on the Lines named; false when it would hold more than
    /// [`MOST_MARKS_PER_DOCUMENT`].
    pub fn set(
        &mut self,
        owner: &str,
        label: &str,
        document: DocumentId,
        marks: Vec<RowMark>,
    ) -> bool {
        let held = self
            .owners
            .get(owner)
            .and_then(|owned| owned.documents.get(&document.0));
        let new_lines = marks
            .iter()
            .filter(|mark| held.is_none_or(|lines| !lines.contains_key(&mark.line.0)))
            .count();
        if held.map_or(0, BTreeMap::len) + new_lines > MOST_MARKS_PER_DOCUMENT {
            return false;
        }
        if marks.is_empty() {
            return true;
        }
        let owned = self.owners.entry(owner.to_owned()).or_default();
        owned.label = label.to_owned();
        let lines = owned.documents.entry(document.0).or_default();
        for mark in marks {
            lines.insert(mark.line.0, mark);
        }
        self.note_change(document);
        true
    }

    /// Clears the owner's marks on `lines`, or on every Line when `lines` is empty.
    pub fn clear(&mut self, owner: &str, document: DocumentId, lines: &[LineId]) {
        let Some(owned) = self.owners.get_mut(owner) else {
            return;
        };
        let Some(held) = owned.documents.get_mut(&document.0) else {
            return;
        };
        if lines.is_empty() {
            held.clear();
        }
        for line in lines {
            held.remove(&line.0);
        }
        if held.is_empty() {
            owned.documents.remove(&document.0);
        }
        if owned.documents.is_empty() {
            self.owners.remove(owner);
        }
        self.note_change(document);
    }

    pub fn clear_owner(&mut self, owner: &str) {
        if let Some(owned) = self.owners.remove(owner) {
            for document in owned.documents.into_keys() {
                self.note_change(DocumentId(document));
            }
        }
    }

    /// Drops the marks of every Document not in `open`.
    pub fn keep_only(&mut self, open: &[DocumentId]) {
        self.owners.retain(|_, owned| {
            owned
                .documents
                .retain(|document, _| open.contains(&DocumentId(*document)));
            !owned.documents.is_empty()
        });
    }

    pub fn of(&self, owner: &str, document: DocumentId) -> impl Iterator<Item = &RowMark> {
        self.owners
            .get(owner)
            .and_then(|owned| owned.documents.get(&document.0))
            .into_iter()
            .flat_map(BTreeMap::values)
    }

    /// Each Document `owner` marked, with the first mark on it and how many there are.
    pub fn documents_of(&self, owner: &str) -> impl Iterator<Item = (DocumentId, &RowMark, usize)> {
        self.owners
            .get(owner)
            .into_iter()
            .flat_map(|owned| &owned.documents)
            .filter_map(|(document, marks)| {
                let first = marks.values().next()?;
                Some((DocumentId(*document), first, marks.len()))
            })
    }

    /// Every owner's marks on `document`, in owner order, then by Line id.
    pub fn shown(&self, document: DocumentId) -> impl Iterator<Item = ShownMark<'_>> {
        self.owners.iter().flat_map(move |(owner, owned)| {
            owned
                .documents
                .get(&document.0)
                .into_iter()
                .flat_map(BTreeMap::values)
                .map(move |mark| ShownMark {
                    owner,
                    label: &owned.label,
                    mark,
                })
        })
    }

    /// The Documents whose marks changed since the last call.
    pub fn take_changed(&mut self) -> Vec<DocumentId> {
        std::mem::take(&mut self.changed)
    }

    fn note_change(&mut self, document: DocumentId) {
        if !self.changed.contains(&document) {
            self.changed.push(document);
        }
    }
}
