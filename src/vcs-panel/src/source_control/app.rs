use std::io;
use std::path::Path;
use std::sync::Arc;

use gpui::{App, Task, Window};
use hikari_document::DocumentId;

pub type Trash = Arc<dyn Fn(&Path) -> io::Result<()> + Send + Sync>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnsavedDocument {
    pub id: DocumentId,
    pub title: String,
}

/// What source control needs from the app around it.
pub trait SourceControlApp {
    fn is_trusted(&self, folder: &Path, cx: &App) -> bool;
    fn trust_folder(&self, folder: &Path, window: &mut Window, cx: &mut App);

    /// Whether the document has changes that aren't on disk.
    fn is_unsaved(&self, id: DocumentId, cx: &App) -> bool;
    /// Puts what the user is typing into its document.
    fn finish_edits(&self, cx: &mut App);
    /// Whether the document is on disk now. A failure was already shown.
    fn save_document(&self, id: DocumentId, cx: &mut App) -> Task<bool>;

    /// Git removed the documents' files, so what they show isn't unsaved work.
    fn note_removed(&self, documents: Vec<DocumentId>, cx: &mut App);
    /// Reads the documents without unsaved changes again if their files are different now.
    fn reload_changed(&self, documents: Vec<DocumentId>, cx: &mut App);

    fn trash(&self) -> Trash;
    fn open_file(&self, path: &Path, window: &mut Window, cx: &mut App);
    fn show_in_folder(&self, path: &Path, cx: &mut App);
    fn open_folder(&self, window: &mut Window, cx: &mut App);
    fn choose_git(&self, window: &mut Window, cx: &mut App);
}
