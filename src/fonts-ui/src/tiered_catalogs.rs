use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, MutexGuard, PoisonError};

use futures::channel::mpsc::{UnboundedReceiver, UnboundedSender, unbounded};
use hikari_fonts::catalogs::default_lower;
use hikari_fonts::{Catalog, FontCatalogs, RenameClash, same_no_case};
use hikari_settings::{
    ClashAction, ClashChoice, FileProblem, Tier, landing_name_by, project_path_of,
};
use hikari_shell::controls::TierTransfer;
use hikari_workspace::list_files::{
    FONT_CATALOGS_FORMAT, FontCatalogItem, ListFile, ListReport, ListWrite,
    font_catalogs_from_toml, font_catalogs_to_toml, read_legacy_font_catalogs,
};

const TIER_STORE: &str = "fontCatalogs";
const FILE_NAME: &str = "fonts.toml";
const LEGACY_FILE_NAME: &str = "FontCatalogs.txt";

/// One catalogue of one tier. A project's catalogue stays tied to its project, so an answer given
/// after another project opened never reaches that project's, or the user's, catalogue of the same name.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CatalogKey {
    pub name: String,
    project: Option<PathBuf>,
}

impl CatalogKey {
    pub fn tier(&self) -> Tier {
        match self.project {
            Some(_) => Tier::Project,
            None => Tier::Mine,
        }
    }

    fn renamed(&self, name: &str) -> Self {
        Self {
            name: name.to_owned(),
            project: self.project.clone(),
        }
    }
}

/// A row of the catalogue list. The project's catalogue of the same name hides one of the user's.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CatalogRow {
    pub key: CatalogKey,
    pub hidden: bool,
    pub fonts: usize,
}

/// The catalogue of the other tier that has the name of one being copied or moved there.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct CatalogClash {
    pub name: String,
    /// The free name offered for a rename.
    pub suggestion: String,
}

/// The file that could not be written.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct NotSaved(pub PathBuf);

/// Something to tell the user about a catalogue file.
#[derive(Clone, Debug, PartialEq, Eq)]
pub(crate) enum FileNews {
    /// `FontCatalogs.txt` of HikariSub legacy became `fonts.toml`.
    Converted { legacy: PathBuf, file: PathBuf },
    /// The file could not be read, so its catalogues are missing for now.
    Damaged(FileProblem),
    /// The damaged file was set aside while saving a new one.
    Replaced(FileProblem),
    /// An edit is still not on disk, for example because another program keeps the folder locked.
    NotSaved(NotSaved),
}

/// What happened to the catalogue files, which a background retry may add to at any time.
struct News {
    items: Mutex<Vec<FileNews>>,
    added: UnboundedSender<()>,
}

impl News {
    fn items(&self) -> MutexGuard<'_, Vec<FileNews>> {
        self.items.lock().unwrap_or_else(PoisonError::into_inner)
    }

    fn add(&self, item: FileNews) {
        self.items().push(item);
        let _ = self.added.unbounded_send(());
    }
}

struct CatalogStore {
    catalogs: FontCatalogs,
    file: Arc<ListFile>,
    news: Arc<News>,
    dirty: bool,
}

impl CatalogStore {
    fn open(file: Arc<ListFile>, news: &Arc<News>) -> Self {
        let mut catalogs = FontCatalogs::with_default_order(default_lower());
        let items = file
            .read()
            .and_then(|items| font_catalogs_from_toml(&items).ok())
            .unwrap_or_default();
        catalogs.load(&named_catalogs(items));
        Self {
            catalogs,
            file,
            news: news.clone(),
            dirty: false,
        }
    }

    fn save(&mut self) -> Result<(), NotSaved> {
        let path = self.file.path();
        if !self.dirty || (self.catalogs.names().is_empty() && !path.exists()) {
            self.dirty = false;
            return Ok(());
        }
        let items: Vec<FontCatalogItem> = self
            .catalogs
            .catalogs()
            .iter()
            .map(|c| FontCatalogItem {
                name: c.name.clone(),
                fonts: c.fonts.clone(),
            })
            .collect();
        if self.file.write(font_catalogs_to_toml(&items)) == ListWrite::Failed {
            let not_saved = NotSaved(path);
            let told_by_the_caller = FileNews::NotSaved(not_saved.clone());
            self.news.items().retain(|item| *item != told_by_the_caller);
            return Err(not_saved);
        }
        self.dirty = false;
        Ok(())
    }

    /// [`Self::save`], and what still waits for another program to finish with the folder.
    fn finish(&mut self) -> Result<(), NotSaved> {
        self.save()?;
        if self.file.flush() {
            Ok(())
        } else {
            self.dirty = true;
            Err(NotSaved(self.file.path()))
        }
    }
}

pub(crate) fn named_catalogs(items: Vec<FontCatalogItem>) -> Vec<Catalog> {
    items
        .into_iter()
        .filter(|item| !item.name.trim().is_empty())
        .map(|item| Catalog {
            name: item.name.trim().to_owned(),
            fonts: item
                .fonts
                .iter()
                .map(|font| font.trim().to_owned())
                .filter(|font| !font.is_empty())
                .collect(),
        })
        .collect()
}

pub(crate) fn same_name(a: &str, b: &str) -> bool {
    same_no_case(a, b, default_lower().as_ref())
}

struct ProjectCatalogs {
    root: PathBuf,
    store: CatalogStore,
}

/// The user's font catalogues and those of the open project, whose names hide the user's.
pub(crate) struct TieredCatalogs {
    mine: CatalogStore,
    project: Option<ProjectCatalogs>,
    visible: FontCatalogs,
    news: Arc<News>,
    news_added: Option<UnboundedReceiver<()>>,
}

impl TieredCatalogs {
    pub fn open(folder: &Path) -> Self {
        let (added, news_added) = unbounded();
        let news = Arc::new(News {
            items: Mutex::default(),
            added,
        });
        let file = ListFile::new(
            folder.join(FILE_NAME),
            Some(folder.join(LEGACY_FILE_NAME)),
            &FONT_CATALOGS_FORMAT,
            Some(Arc::new(|legacy| {
                read_legacy_font_catalogs(legacy).map(|c| font_catalogs_to_toml(&c))
            })),
            report_to(&news),
        );
        let mine = CatalogStore::open(file, &news);
        let visible = mine.catalogs.clone();
        Self {
            mine,
            project: None,
            visible,
            news,
            news_added: Some(news_added),
        }
    }

    /// What happened to the files since the last call. A file that isn't saved is written again by
    /// the next save.
    pub fn take_news(&mut self) -> Vec<FileNews> {
        let news = std::mem::take(&mut *self.news.items());
        for item in &news {
            let FileNews::NotSaved(NotSaved(path)) = item else {
                continue;
            };
            let project = self.project.as_mut().map(|p| &mut p.store);
            for store in project.into_iter().chain([&mut self.mine]) {
                store.dirty |= store.file.path() == *path;
            }
        }
        news
    }

    /// Wakes when [`Self::take_news`] has something new; `None` after the first call.
    pub fn news_added(&mut self) -> Option<UnboundedReceiver<()>> {
        self.news_added.take()
    }

    pub fn project_root(&self) -> Option<&Path> {
        self.project.as_ref().map(|p| p.root.as_path())
    }

    /// Saves the catalogues of the project that was open, then shows those of `root`.
    pub fn open_project(&mut self, root: Option<PathBuf>) -> Result<(), NotSaved> {
        let saved = match &mut self.project {
            Some(before) => before.store.finish(),
            None => Ok(()),
        };
        self.project = root.and_then(|root| {
            let path = project_path_of(TIER_STORE, &root)?;
            let file =
                ListFile::in_project(&root, path, &FONT_CATALOGS_FORMAT, report_to(&self.news));
            Some(ProjectCatalogs {
                store: CatalogStore::open(file, &self.news),
                root,
            })
        });
        self.show();
        saved
    }

    /// Every catalogue in use: the project's, and the user's without those it hides.
    pub fn visible(&self) -> &FontCatalogs {
        &self.visible
    }

    pub fn mine(&self) -> &FontCatalogs {
        &self.mine.catalogs
    }

    pub fn rows(&self) -> Vec<CatalogRow> {
        let project = self.project.iter().flat_map(|p| {
            p.store.catalogs.names().iter().map(|name| CatalogKey {
                name: name.clone(),
                project: Some(p.root.clone()),
            })
        });
        let mine = self.mine.catalogs.names().iter().map(|name| CatalogKey {
            name: name.clone(),
            project: None,
        });
        project
            .chain(mine)
            .map(|key| CatalogRow {
                hidden: key.tier() == Tier::Mine && self.in_project(&key.name),
                fonts: self.find(&key).map_or(0, |c| c.fonts.len()),
                key,
            })
            .collect()
    }

    fn in_project(&self, name: &str) -> bool {
        self.project
            .as_ref()
            .is_some_and(|p| p.store.catalogs.find_no_case(name).is_some())
    }

    /// The catalogue in use under `name`, whatever its case.
    pub fn key(&self, name: &str) -> Option<CatalogKey> {
        let found = self.visible.find_no_case(name)?;
        Some(CatalogKey {
            name: found.name.clone(),
            project: self
                .project
                .as_ref()
                .filter(|p| p.store.catalogs.find(&found.name).is_some())
                .map(|p| p.root.clone()),
        })
    }

    pub fn find(&self, key: &CatalogKey) -> Option<&Catalog> {
        let store = match &key.project {
            None => &self.mine,
            Some(root) => &self.project.as_ref().filter(|p| p.root == *root)?.store,
        };
        store.catalogs.find(&key.name)
    }

    fn store_mut(&mut self, key: &CatalogKey) -> Option<&mut CatalogStore> {
        match &key.project {
            None => Some(&mut self.mine),
            Some(root) => self
                .project
                .as_mut()
                .filter(|p| p.root == *root)
                .map(|p| &mut p.store),
        }
    }

    fn edit<R>(
        &mut self,
        key: &CatalogKey,
        change: impl FnOnce(&mut FontCatalogs) -> R,
    ) -> Option<R> {
        self.find(key)?;
        let store = self.store_mut(key)?;
        let result = change(&mut store.catalogs);
        store.dirty = true;
        self.show();
        Some(result)
    }

    /// Adds an empty catalogue; [`Tier::Project`] without a project makes it the user's.
    pub fn create(&mut self, name: &str, tier: Tier) -> Option<CatalogKey> {
        let project = match tier {
            Tier::Project => self.project_root().map(Path::to_owned),
            Tier::Mine => None,
        };
        let key = CatalogKey {
            name: name.to_owned(),
            project,
        };
        let store = self.store_mut(&key)?;
        if !store.catalogs.add_catalog(name) {
            return None;
        }
        store.dirty = true;
        self.show();
        Some(key)
    }

    pub fn set_fonts(&mut self, key: &CatalogKey, fonts: &[String], add: bool) -> bool {
        let changes = self.find(key).is_some_and(|c| {
            fonts
                .iter()
                .any(|font| c.fonts.iter().any(|f| f == font) != add)
        });
        changes
            && self
                .edit(key, |catalogs| {
                    for font in fonts {
                        if add {
                            catalogs.add_font(&key.name, font);
                        } else {
                            catalogs.remove_font(&key.name, font);
                        }
                    }
                })
                .is_some()
    }

    /// Renames a catalogue; `clash` answers for one of the same tier that has the new name.
    pub fn rename(
        &mut self,
        key: &CatalogKey,
        name: &str,
        clash: RenameClash,
    ) -> Option<CatalogKey> {
        self.edit(key, |catalogs| {
            catalogs.rename(&key.name, name, Some(&mut || clash))
        })
        .filter(|renamed| *renamed)
        .map(|_| key.renamed(name))
    }

    pub fn remove(&mut self, key: &CatalogKey) -> bool {
        self.edit(key, |catalogs| catalogs.remove(&key.name))
            .is_some()
    }

    pub fn edit_mine(&mut self, change: impl FnOnce(&mut FontCatalogs)) {
        change(&mut self.mine.catalogs);
        self.mine.dirty = true;
        self.show();
    }

    fn other_tier(&self, key: &CatalogKey) -> Option<(&FontCatalogs, Option<PathBuf>)> {
        let project = self.project.as_ref()?;
        Some(match key.tier() {
            Tier::Mine => (&project.store.catalogs, Some(project.root.clone())),
            Tier::Project => (&self.mine.catalogs, None),
        })
    }

    pub fn clash(&self, key: &CatalogKey) -> Option<CatalogClash> {
        let (target, _) = self.other_tier(key)?;
        let taken = target.find_no_case(&key.name)?;
        let rename = ClashChoice {
            action: ClashAction::Rename,
            new_name: String::new(),
        };
        let suggestion = landing_name_by(target.names(), &taken.name, &rename, same_name)?;
        Some(CatalogClash {
            name: key.name.clone(),
            suggestion,
        })
    }

    /// Copies or moves a catalogue to the other tier. Nothing changes when that tier can't be saved.
    /// A move takes it from its old place only once the new file is written, so while another
    /// program keeps that file's folder locked it stays in both. `Ok(None)` when it was skipped, or
    /// is gone.
    pub fn transfer(
        &mut self,
        key: &CatalogKey,
        choice: &ClashChoice,
        transfer: TierTransfer,
    ) -> Result<Option<CatalogKey>, NotSaved> {
        let Some(fonts) = self.find(key).map(|c| c.fonts.clone()) else {
            return Ok(None);
        };
        let Some((target, project)) = self.other_tier(key) else {
            return Ok(None);
        };
        let Some(name) = landing_name_by(target.names(), &key.name, choice, same_name) else {
            return Ok(None);
        };
        let landed = CatalogKey { name, project };
        let Some(store) = self.store_mut(&landed) else {
            return Ok(None);
        };
        let before = (store.catalogs.clone(), store.dirty);
        let replaced = store.catalogs.find_no_case(&landed.name);
        if let Some(replaced) = replaced.map(|c| c.name.clone()) {
            store.catalogs.remove(&replaced);
        }
        store.catalogs.load(&[Catalog {
            name: landed.name.clone(),
            fonts,
        }]);
        store.dirty = true;
        if let Err(not_saved) = store.save() {
            (store.catalogs, store.dirty) = before;
            return Err(not_saved);
        }
        let written = match transfer {
            TierTransfer::Move => store.finish(),
            TierTransfer::Copy => Ok(()),
        };
        if transfer == TierTransfer::Move && written.is_ok() {
            self.remove(key);
        }
        self.show();
        let _retried_on_the_next_save = self.save();
        written.map(|()| Some(landed))
    }

    pub fn is_dirty(&self) -> bool {
        self.mine.dirty || self.project.as_ref().is_some_and(|p| p.store.dirty)
    }

    /// Writes both tiers, as far as they changed.
    pub fn save(&mut self) -> Result<(), NotSaved> {
        let mine = self.mine.save();
        match &mut self.project {
            Some(project) => project.store.save().and(mine),
            None => mine,
        }
    }

    /// [`Self::save`] for a program about to end.
    pub fn finish(&mut self) -> Result<(), NotSaved> {
        let mine = self.mine.finish();
        match &mut self.project {
            Some(project) => project.store.finish().and(mine),
            None => mine,
        }
    }

    fn show(&mut self) {
        let mut visible = FontCatalogs::with_default_order(default_lower());
        if let Some(project) = &self.project {
            visible.load(&in_name_order(&project.store.catalogs, |_| true));
        }
        visible.load(&in_name_order(&self.mine.catalogs, |name| {
            !self.in_project(name)
        }));
        self.visible = visible;
    }
}

fn in_name_order(catalogs: &FontCatalogs, keep: impl Fn(&str) -> bool) -> Vec<Catalog> {
    catalogs
        .names()
        .iter()
        .filter(|name| keep(name))
        .filter_map(|name| catalogs.find(name).cloned())
        .collect()
}

fn report_to(news: &Arc<News>) -> ListReport {
    let [converted, damaged, replaced, unsaved] = std::array::from_fn(|_| news.clone());
    ListReport {
        converted: Some(Arc::new(move |legacy, file| {
            let (legacy, file) = (legacy.to_owned(), file.to_owned());
            converted.add(FileNews::Converted { legacy, file });
        })),
        problem: Some(Arc::new(move |problem| {
            damaged.add(FileNews::Damaged(problem.clone()));
        })),
        replaced: Some(Arc::new(move |problem| {
            replaced.add(FileNews::Replaced(problem.clone()));
        })),
        unsaved: Some(Arc::new(move |path| {
            unsaved.add(FileNews::NotSaved(NotSaved(path.to_owned())));
        })),
    }
}

#[cfg(test)]
mod tests {
    use std::fs;
    use std::sync::atomic::{AtomicU64, Ordering};

    use hikari_settings::FolderLock;

    use super::*;

    struct Folder(PathBuf);

    impl Folder {
        fn new() -> Self {
            static NEXT: AtomicU64 = AtomicU64::new(0);
            let folder = std::env::temp_dir().join(format!(
                "hikari-tiered-catalogs-{}-{}",
                std::process::id(),
                NEXT.fetch_add(1, Ordering::Relaxed)
            ));
            let _ = fs::remove_dir_all(&folder);
            for sub in ["mine", "one", "two"] {
                fs::create_dir_all(folder.join(sub)).unwrap();
            }
            Self(folder)
        }

        fn at(&self, sub: &str) -> PathBuf {
            self.0.join(sub)
        }

        fn open(&self, project: &str) -> TieredCatalogs {
            let mut catalogs = TieredCatalogs::open(&self.at("mine"));
            catalogs.open_project(Some(self.at(project))).unwrap();
            catalogs
        }
    }

    impl Drop for Folder {
        fn drop(&mut self) {
            let _ = fs::remove_dir_all(&self.0);
        }
    }

    fn fonts_of(catalogs: &TieredCatalogs, name: &str) -> Vec<String> {
        let found = catalogs.key(name).and_then(|key| catalogs.find(&key));
        found.map(|c| c.fonts.clone()).unwrap_or_default()
    }

    #[test]
    fn a_projects_catalogues_hide_mine_until_it_closes() {
        let folder = Folder::new();
        let mut catalogs = folder.open("one");
        let mine = catalogs.create("Anime", Tier::Mine).unwrap();
        catalogs.set_fonts(&mine, &["Arial".into()], true);
        let project = catalogs.create("anime", Tier::Project).unwrap();
        catalogs.set_fonts(&project, &["Verdana".into()], true);
        assert_eq!(fonts_of(&catalogs, "Anime"), ["Verdana"]);
        let hidden: Vec<bool> = catalogs.rows().iter().map(|row| row.hidden).collect();
        assert_eq!(hidden, [false, true]);

        catalogs.open_project(Some(folder.at("two"))).unwrap();
        assert_eq!(fonts_of(&catalogs, "anime"), ["Arial"]);
        let other = catalogs.create("anime", Tier::Project).unwrap();
        assert!(!catalogs.remove(&project));
        assert!(!catalogs.set_fonts(&project, &["Georgia".into()], true));
        assert!(catalogs.find(&other).is_some() && catalogs.find(&mine).is_some());

        catalogs.finish().unwrap();
        assert_eq!(fonts_of(&folder.open("one"), "anime"), ["Verdana"]);
        assert_eq!(
            fonts_of(&TieredCatalogs::open(&folder.at("mine")), "anime"),
            ["Arial"]
        );
    }

    #[test]
    fn a_catalogue_that_cannot_be_moved_stays() {
        let folder = Folder::new();
        fs::write(folder.at("one/.hikari"), "a file, not a folder").unwrap();
        let mut catalogs = folder.open("one");
        let mine = catalogs.create("Anime", Tier::Mine).unwrap();
        let choice = ClashChoice::default();
        assert!(
            catalogs
                .transfer(&mine, &choice, TierTransfer::Move)
                .is_err()
        );
        assert!(catalogs.find(&mine).is_some());
        assert_eq!(catalogs.rows().len(), 1);
        assert_eq!(catalogs.take_news(), []);

        catalogs.open_project(Some(folder.at("two"))).unwrap();
        let moved = catalogs.transfer(&mine, &choice, TierTransfer::Move);
        assert_eq!(moved.unwrap().map(|key| key.tier()), Some(Tier::Project));
        assert!(catalogs.find(&mine).is_none());
        assert!(TieredCatalogs::open(&folder.at("mine")).rows().is_empty());
        assert_eq!(folder.open("two").rows().len(), 1);
    }

    #[test]
    fn a_move_into_a_locked_folder_keeps_the_catalogue_in_its_old_file() {
        let folder = Folder::new();
        let mut catalogs = folder.open("one");
        let mine = catalogs.create("Anime", Tier::Mine).unwrap();
        catalogs.finish().unwrap();
        let other_program = FolderLock::try_lock(&folder.at("one/.hikari/catalogs"))
            .unwrap()
            .unwrap();

        let moved = catalogs.transfer(&mine, &ClashChoice::default(), TierTransfer::Move);
        assert!(moved.is_err());
        assert_eq!(TieredCatalogs::open(&folder.at("mine")).rows().len(), 1);

        drop(other_program);
        catalogs.finish().unwrap();
        assert_eq!(folder.open("one").rows().len(), 2);
    }
}
