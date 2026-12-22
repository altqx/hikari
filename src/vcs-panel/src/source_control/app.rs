use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::{App, Window};
use hikari_document::DocumentId;

pub type Trash = Arc<dyn Fn(&Path) -> io::Result<()> + Send + Sync>;
pub type FolderChosen = Box<dyn FnOnce(PathBuf, &mut App)>;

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
    fn show_in_folder(&self, path: &Path, cx: &mut App);
    fn open_folder(&self, window: &mut Window, cx: &mut App);
    /// Opens a project in the folder.
    fn open_project(&self, folder: &Path, window: &mut Window, cx: &mut App);
    /// Where a clone goes unless the user picks another folder.
    fn projects_folder(&self, cx: &App) -> PathBuf;
    fn choose_folder(&self, chosen: FolderChosen, cx: &mut App);
    /// The program that Git and SSH start to ask for a sign-in.
    fn askpass_helper(&self) -> Option<PathBuf>;
    fn choose_git(&self, window: &mut Window, cx: &mut App);
}
