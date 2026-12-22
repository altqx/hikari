use hikari_document::DocumentId;
use hikari_grid_core::LineComparison;

pub const COMPARE_WITH_REFERENCE_COMMAND_ID: &str = "GLOBAL_COMPARE_WITH_REFERENCE";

/// The app's subtitle comparison between two documents, as the reference panel reads it.
pub trait ReferenceComparison {
    /// The document compared with `target`, when `target` is one side of the comparison.
    fn partner(&self, target: DocumentId) -> Option<DocumentId>;

    /// Per-row comparison of `document`, indexed by document row.
    fn table(&self, document: DocumentId) -> Option<&[LineComparison]>;

    /// Row of the partner document matched to `row` of `target`.
    fn matched_row(&self, target: DocumentId, row: usize) -> Option<usize> {
        self.table(target)?.get(row)?.matched_row
    }
}

/// Whether "Compare with reference" is enabled: qt-final enables it whenever there is an editing target.
pub fn can_compare_with_reference(editing_target: Option<DocumentId>) -> bool {
    editing_target.is_some()
}
