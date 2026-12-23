use std::collections::HashSet;
use std::io;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::{App, Task, Window};
use hikari_document::{BackgroundLoadOptions, DocumentId, LineId};

pub type Trash = Arc<dyn Fn(&Path) -> io::Result<()> + Send + Sync>;
pub type FolderChosen = Box<dyn FnOnce(PathBuf, &mut App)>;

/// Whether the user keeps a file, by its path in the repository, from AI.
pub type KeptFromAi = Arc<dyn Fn(&str) -> bool + Send + Sync>;

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AiQuestion {
    pub rules: &'static str,
    pub data: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct UnsavedDocument {
    pub id: DocumentId,
    pub title: String,
}

/// What source control needs from the app around it.
pub trait SourceControlApp {
    fn is_trusted(&self, folder: &Path, cx: &App) -> bool;
    fn trust_folder(&self, folder: &Path, window: &mut Window, cx: &mut App);

    fn is_unsaved(&self, id: DocumentId, cx: &App) -> bool;
    fn finish_edits(&self, cx: &mut App);
    fn save_document(&self, id: DocumentId, cx: &mut App) -> Task<bool>;

    fn note_removed(&self, documents: Vec<DocumentId>, cx: &mut App);
    fn reload_changed(&self, documents: Vec<DocumentId>, cx: &mut App);

    fn trash(&self) -> Trash;
    fn shown_lines(&self, cx: &App) -> Option<HashSet<LineId>>;
    fn load_options(&self) -> BackgroundLoadOptions;
    fn open_file(&self, path: &Path, window: &mut Window, cx: &mut App);
    fn open_at_line(&self, path: &Path, index: usize, window: &mut Window, cx: &mut App);
    fn show_in_folder(&self, path: &Path, cx: &mut App);
    fn open_folder(&self, window: &mut Window, cx: &mut App);
    fn open_project(&self, folder: &Path, window: &mut Window, cx: &mut App);
    fn projects_folder(&self, cx: &App) -> PathBuf;
    fn choose_folder(&self, chosen: FolderChosen, cx: &mut App);
    fn askpass_helper(&self) -> Option<PathBuf>;
    fn driver_program(&self) -> Option<PathBuf>;
    fn choose_git(&self, window: &mut Window, cx: &mut App);

    fn can_ask_ai(&self, cx: &App) -> bool;
    fn kept_from_ai(&self, repository: &Path, project: Option<&Path>, cx: &App) -> KeptFromAi;
    fn ask_ai(&self, question: AiQuestion, cx: &mut App) -> Task<Result<String, String>>;
}
