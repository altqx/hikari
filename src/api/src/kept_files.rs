use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::{Mutex, PoisonError};

use crate::folder::excluded_path;

/// What a folder's Project settings keep from AI.
#[derive(Clone, Debug, PartialEq, Eq)]
pub enum ProjectList {
    NoProject,
    Globs(Vec<String>),
    /// This settings file is there but can't be read, so what it keeps isn't known.
    Unreadable(PathBuf),
}

#[derive(Clone, Debug, PartialEq, Eq)]
pub enum Kept {
    No,
    Listed,
    /// All files of a Project are kept while this settings file of it can't be read.
    Unreadable(PathBuf),
}

/// The files kept from AI by the lists of every Project they lie in. Reads each list once.
pub struct KeptFiles<F> {
    everywhere: Vec<String>,
    also_folders: Vec<PathBuf>,
    read: F,
    known: Mutex<HashMap<PathBuf, ProjectList>>,
}

impl<F: Fn(&Path) -> ProjectList> KeptFiles<F> {
    /// `everywhere` counts in every Project and in `also_folders`, whether these are Projects or
    /// not.
    pub fn new(everywhere: Vec<String>, also_folders: Vec<PathBuf>, read: F) -> Self {
        Self {
            everywhere,
            also_folders,
            read,
            known: Mutex::default(),
        }
    }

    pub fn look_at(&self, path: &Path, is_folder: bool) -> Kept {
        let mut known = self.known.lock().unwrap_or_else(PoisonError::into_inner);
        let mut kept = Kept::No;
        for folder in path.ancestors() {
            let is_itself = folder == path;
            if is_itself && !is_folder {
                continue;
            }
            let list = known
                .entry(folder.to_path_buf())
                .or_insert_with(|| self.list_of(folder));
            match (list, path.strip_prefix(folder)) {
                (ProjectList::Unreadable(file), _) if kept == Kept::No => {
                    kept = Kept::Unreadable(file.clone());
                }
                (ProjectList::Globs(globs), Ok(inside)) if !is_itself => {
                    let inside = inside.to_string_lossy().replace('\\', "/");
                    if excluded_path(&inside, is_folder, &self.everywhere)
                        || excluded_path(&inside, is_folder, globs)
                    {
                        return Kept::Listed;
                    }
                }
                _ => {}
            }
        }
        kept
    }

    fn list_of(&self, folder: &Path) -> ProjectList {
        match (self.read)(folder) {
            ProjectList::NoProject if self.also_folders.iter().any(|it| it == folder) => {
                ProjectList::Globs(Vec::new())
            }
            list => list,
        }
    }
}
