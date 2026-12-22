use std::io;
use std::path::Path;
use std::sync::Arc;

use gpui::{App, Window};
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
    fn trust_folder(&self, folder: &Path, cx: &mut App);

    /// The open documents under `folder` with changes that aren't on disk.
    fn unsaved_documents(&self, folder: &Path, cx: &mut App) -> Vec<UnsavedDocument>;
    /// Whether the document is on disk now. A failure was already shown.
    fn save_document(&self, id: DocumentId, cx: &mut App) -> bool;

    fn trash(&self) -> Trash;
    fn open_file(&self, path: &Path, window: &mut Window, cx: &mut App);
    fn show_in_explorer(&self, path: &Path, window: &mut Window, cx: &mut App);
    fn open_folder(&self, window: &mut Window, cx: &mut App);
    fn choose_git(&self, window: &mut Window, cx: &mut App);
}
