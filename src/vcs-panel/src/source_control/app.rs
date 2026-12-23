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
    /// The Lines that the Grid's filter shows; `None` without a Grid.
    fn shown_lines(&self, cx: &App) -> Option<HashSet<LineId>>;
    /// How files are read when they open.
    fn load_options(&self) -> BackgroundLoadOptions;
    fn open_file(&self, path: &Path, window: &mut Window, cx: &mut App);
    /// Opens subtitles with the Line at `index` in the file selected.
    fn open_at_line(&self, path: &Path, index: usize, window: &mut Window, cx: &mut App);
    fn show_in_folder(&self, path: &Path, cx: &mut App);
    fn open_folder(&self, window: &mut Window, cx: &mut App);
    /// Opens a project in the folder.
    fn open_project(&self, folder: &Path, window: &mut Window, cx: &mut App);
    /// Where a clone goes unless the user picks another folder.
    fn projects_folder(&self, cx: &App) -> PathBuf;
    fn choose_folder(&self, chosen: FolderChosen, cx: &mut App);
    /// The program that Git and SSH start to ask for a sign-in.
    fn askpass_helper(&self) -> Option<PathBuf>;
    /// The program that Git starts to merge and compare subtitles, also after an update or a
    /// restart. `None` when Git can't start HikariSub.
    fn driver_program(&self) -> Option<PathBuf>;
    fn choose_git(&self, window: &mut Window, cx: &mut App);

    /// Whether AI is on and has a model to ask.
    fn can_ask_ai(&self, cx: &App) -> bool;
    /// By the lists of the repository, of `project`, and of the window used last.
    fn kept_from_ai(&self, repository: &Path, project: Option<&Path>, cx: &App) -> KeptFromAi;
    /// The answer, or what to tell the user about why there is none. Dropping the task takes the
    /// question back.
    fn ask_ai(&self, question: AiQuestion, cx: &mut App) -> Task<Result<String, String>>;
}
