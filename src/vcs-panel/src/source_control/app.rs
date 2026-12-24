use std::collections::{BTreeSet, HashSet};
use std::io;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use gpui::{App, Task, Window};
use hikari_document::{BackgroundLoadOptions, DocumentId, LineId};

use super::text::tr_args;

pub type Trash = Arc<dyn Fn(&Path) -> io::Result<()> + Send + Sync>;
pub type FolderChosen = Box<dyn FnOnce(PathBuf, &mut App)>;

pub const UNREADABLE_SETTINGS: &str = "project-settings-unreadable-kept-from-ai";

type Look = dyn Fn(&str) -> Result<bool, PathBuf> + Send + Sync;

/// The files that the user keeps from AI, by their paths in the repository.
#[derive(Clone)]
pub struct KeptFromAi {
    look: Arc<Look>,
    unreadable: Arc<Mutex<BTreeSet<PathBuf>>>,
}

impl KeptFromAi {
    /// `look` fails with the settings file of a Project that can't be read. All files of that
    /// Project are kept.
    pub fn new(look: impl Fn(&str) -> Result<bool, PathBuf> + Send + Sync + 'static) -> Self {
        Self {
            look: Arc::new(look),
            unreadable: Arc::default(),
        }
    }

    pub fn keeps(&self, path: &str) -> bool {
        (self.look)(path).unwrap_or_else(|settings_file| {
            let unreadable = self.unreadable.lock();
            let mut unreadable = unreadable.unwrap_or_else(PoisonError::into_inner);
            unreadable.insert(settings_file);
            true
        })
    }

    /// The settings files that couldn't be read for the files asked about so far.
    pub fn unreadable(&self) -> Vec<PathBuf> {
        let unreadable = self.unreadable.lock();
        let unreadable = unreadable.unwrap_or_else(PoisonError::into_inner);
        unreadable.iter().cloned().collect()
    }

    pub(crate) fn why(&self, cx: &App) -> Option<String> {
        let files = self.unreadable();
        let lines = files.iter().map(|file| {
            let path = file.to_string_lossy();
            tr_args(cx, UNREADABLE_SETTINGS, [("path", path.into())]).to_string()
        });
        (!files.is_empty()).then(|| lines.collect::<Vec<_>>().join("\n"))
    }
}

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
    /// Asks the user, and trusts the folder when they say so.
    fn ask_to_trust(&self, folder: &Path, cx: &mut App);
    /// The user has said so already.
    fn trust_folder(&self, folder: &Path, cx: &mut App);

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
    fn show_in_explorer(&self, path: &Path, window: &mut Window, cx: &mut App);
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
