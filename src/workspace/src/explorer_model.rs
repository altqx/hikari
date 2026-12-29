use std::borrow::Cow;
use std::collections::{BTreeMap, BTreeSet};
use std::fs::OpenOptions;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;

const MAX_SCAN_DEPTH: usize = 64;

use hikari_document::DEFAULT_ASS_SCRIPT;
use hikari_hss::{ImportOptions, encode_hss, import_ass};
use hikari_settings::{Hub, Settings, SettingsStorage, WindowId, ids};

use crate::explorer::{
    DEFAULT_EXCLUDES, ExplorerFilter, FileKind, classify, file_shown, folder_shown, group_by_name,
    natural_cmp,
};
use crate::project::PROJECT_FOLDER;

/// Row kind shown in the workspace explorer tree.
#[derive(Clone, Copy, Debug, Eq, PartialEq)]
pub enum ExplorerRowKind {
    ProjectSettings,
    Folder,
    Subtitles,
    Video,
    Audio,
    Keyframes,
    Timecodes,
    Fonts,
    Chapters,
    Other,
}

impl ExplorerRowKind {
    pub const fn from_file_kind(kind: FileKind) -> Self {
        match kind {
            FileKind::Subtitles => Self::Subtitles,
            FileKind::Video => Self::Video,
            FileKind::Audio => Self::Audio,
            FileKind::Keyframes => Self::Keyframes,
            FileKind::Timecodes => Self::Timecodes,
            FileKind::Fonts => Self::Fonts,
            FileKind::Chapters => Self::Chapters,
            FileKind::Other => Self::Other,
        }
    }
}

/// One visible row in the flattened workspace explorer tree.
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ExplorerRow {
    pub path: PathBuf,
    pub name: String,
    pub kind: ExplorerRowKind,
    pub depth: usize,
    pub expandable: bool,
    pub expanded: bool,
}

/// One visible file returned by [`ExplorerModel::scan_files`].
#[derive(Clone, Debug, Eq, PartialEq)]
pub struct ScannedFile {
    pub path: PathBuf,
    pub relative: String,
    pub name: String,
    pub kind: FileKind,
}

/// Validation failure for a new or renamed file/folder name.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum NameProblem {
    Empty,
    DotEntry,
    InvalidCharacters,
    AlreadyExists,
}

fn empty_subtitles(path: &Path) -> Option<Cow<'static, [u8]>> {
    let is_hss = path
        .extension()
        .is_some_and(|extension| extension.eq_ignore_ascii_case("hss"));
    if !is_hss {
        return Some(DEFAULT_ASS_SCRIPT.into());
    }
    let mut document = import_ass(DEFAULT_ASS_SCRIPT, &ImportOptions::default())
        .ok()?
        .document;
    document.header.title = None;
    Some(encode_hss(&document).into())
}

/// Failure from an explorer filesystem operation.
#[derive(Clone, Debug, Eq, PartialEq)]
pub enum ExplorerOpError {
    InvalidName(NameProblem),
    RenameFailed,
    TrashFailed,
    CreateFailed,
    CopyFailed,
    MoveFailed,
    IntoSelfOrDescendant,
    AlreadyExists,
    NotFound,
}

/// Pluggable trash handler used by [`ExplorerModel::move_to_trash`].
pub type TrashHandler = Arc<dyn Fn(&Path) -> Result<(), ExplorerOpError> + Send + Sync>;

#[derive(Clone, Debug, Eq, PartialEq, Ord, PartialOrd)]
enum ExpandKey {
    Folder(PathBuf),
    Group(PathBuf),
}

struct Node {
    name: String,
    path: PathBuf,
    folder: bool,
    hidden: bool,
    loaded: bool,
    project_settings: bool,
    children: Vec<Node>,
}

fn clean_path(path: &Path) -> PathBuf {
    let mut out = PathBuf::new();
    for comp in path.components() {
        match comp {
            std::path::Component::CurDir => {}
            other => out.push(other),
        }
    }
    out
}

fn is_same_name_in_other_case(renaming: &Path, name: &str, folder: &Path) -> bool {
    let old = renaming.file_name().unwrap_or_default().to_string_lossy();
    old.to_lowercase() == name.to_lowercase()
        && std::fs::read_dir(folder)
            .is_ok_and(|mut entries| !entries.any(|e| e.is_ok_and(|e| e.file_name() == name)))
}

fn absolute_clean(path: &Path) -> PathBuf {
    if path.as_os_str().is_empty() {
        return PathBuf::new();
    }
    if path.is_absolute() {
        clean_path(path)
    } else if let Ok(cwd) = std::env::current_dir() {
        clean_path(&cwd.join(path))
    } else {
        clean_path(path)
    }
}

fn is_hidden_entry(_name: &str, path: &Path) -> bool {
    #[cfg(windows)]
    {
        use std::os::windows::fs::MetadataExt;
        const FILE_ATTRIBUTE_HIDDEN: u32 = 0x2;
        if let Ok(meta) = std::fs::symlink_metadata(path) {
            return (meta.file_attributes() & FILE_ATTRIBUTE_HIDDEN) != 0;
        }
    }
    #[cfg(not(windows))]
    let _ = path;
    false
}

fn is_same_or_descendant(src: &Path, dst_folder: &Path) -> bool {
    if dst_folder == src || dst_folder.starts_with(src) {
        return true;
    }
    if let (Ok(canon_src), Ok(canon_dst)) = (
        std::fs::canonicalize(src),
        std::fs::canonicalize(dst_folder),
    ) && (canon_dst == canon_src || canon_dst.starts_with(&canon_src))
    {
        return true;
    }
    false
}

fn split_copy_name(name: &str, is_dir: bool) -> (&str, &str) {
    if is_dir {
        return (name, "");
    }
    match name.rfind('.') {
        Some(dot) if dot > 0 => (&name[..dot], &name[dot..]),
        _ => (name, ""),
    }
}

fn disambiguated_copy_target(dst_folder: &Path, name: &str, is_dir: bool) -> Option<PathBuf> {
    let direct = clean_path(&dst_folder.join(name));
    if std::fs::symlink_metadata(&direct).is_err() {
        return Some(direct);
    }
    let (stem, ext) = split_copy_name(name, is_dir);
    let first = clean_path(&dst_folder.join(format!("{stem} copy{ext}")));
    if std::fs::symlink_metadata(&first).is_err() {
        return Some(first);
    }
    for n in 2..=10_000usize {
        let candidate = clean_path(&dst_folder.join(format!("{stem} copy {n}{ext}")));
        if std::fs::symlink_metadata(&candidate).is_err() {
            return Some(candidate);
        }
    }
    None
}

fn copy_dir_recursive(
    src: &Path,
    dst: &Path,
    depth: usize,
    reject_special: bool,
) -> std::io::Result<()> {
    if depth > MAX_SCAN_DEPTH {
        return Err(std::io::Error::other("maximum directory depth exceeded"));
    }
    std::fs::create_dir(dst)?;
    let result = (|| -> std::io::Result<()> {
        for entry in std::fs::read_dir(src)? {
            let entry = entry?;
            let file_type = entry.file_type()?;
            if file_type.is_symlink() || (!file_type.is_dir() && !file_type.is_file()) {
                if reject_special {
                    return Err(std::io::Error::new(
                        std::io::ErrorKind::Unsupported,
                        "cannot copy symlink or special file across devices",
                    ));
                }
                continue;
            }
            let src_path = entry.path();
            let dst_path = dst.join(entry.file_name());
            if file_type.is_dir() {
                copy_dir_recursive(&src_path, &dst_path, depth + 1, reject_special)?;
            } else {
                std::fs::copy(&src_path, &dst_path)?;
            }
        }
        Ok(())
    })();
    if result.is_err() {
        let _ = std::fs::remove_dir_all(dst);
    }
    result
}

fn cross_device_move(
    clean_src: &Path,
    target: &Path,
    file_type: std::fs::FileType,
) -> Result<(), ExplorerOpError> {
    if file_type.is_symlink() || (!file_type.is_dir() && !file_type.is_file()) {
        return Err(ExplorerOpError::MoveFailed);
    }
    let is_dir = file_type.is_dir();
    let copy_res = if is_dir {
        copy_dir_recursive(clean_src, target, 0, true)
    } else {
        std::fs::copy(clean_src, target).map(|_| ())
    };
    if copy_res.is_err() {
        if is_dir {
            let _ = std::fs::remove_dir_all(target);
        } else {
            let _ = std::fs::remove_file(target);
        }
        return Err(ExplorerOpError::MoveFailed);
    }
    let remove_res = if is_dir {
        std::fs::remove_dir_all(clean_src)
    } else {
        std::fs::remove_file(clean_src)
    };
    if remove_res.is_err() {
        return Err(ExplorerOpError::MoveFailed);
    }
    Ok(())
}

#[derive(Clone, Debug)]
pub struct EntryTransfer {
    source: PathBuf,
    folder: PathBuf,
    target: PathBuf,
    file_type: std::fs::FileType,
    moves: bool,
}

impl EntryTransfer {
    pub fn run(&self) -> Result<(), ExplorerOpError> {
        let (source, target) = (&self.source, &self.target);
        if !self.moves {
            let copied = if self.file_type.is_dir() {
                copy_dir_recursive(source, target, 0, false)
            } else {
                std::fs::copy(source, target).map(|_| ())
            };
            return copied.map_err(|_| ExplorerOpError::CopyFailed);
        }
        if source == target {
            return Ok(());
        }
        match std::fs::rename(source, target) {
            Ok(()) => Ok(()),
            Err(err) if is_cross_device_error(&err) => {
                cross_device_move(source, target, self.file_type)
            }
            Err(_) => Err(ExplorerOpError::MoveFailed),
        }
    }
}

fn is_cross_device_error(err: &std::io::Error) -> bool {
    if err.kind() == std::io::ErrorKind::CrossesDevices {
        return true;
    }
    #[cfg(unix)]
    {
        err.raw_os_error() == Some(18)
    }
    #[cfg(windows)]
    {
        err.raw_os_error() == Some(17)
    }
    #[cfg(not(any(unix, windows)))]
    {
        false
    }
}

fn is_subtitle_skeleton_path(path: &Path) -> bool {
    path.extension()
        .is_some_and(|ext| ext.eq_ignore_ascii_case("ass") || ext.eq_ignore_ascii_case("hss"))
}

fn relative_slash(root: &Path, path: &Path) -> String {
    let Ok(rel) = path.strip_prefix(root) else {
        return String::new();
    };
    let parts: Vec<String> = rel
        .components()
        .map(|c| c.as_os_str().to_string_lossy().into_owned())
        .collect();
    parts.join("/")
}

fn invalid_name_char(c: char) -> bool {
    #[cfg(windows)]
    {
        matches!(
            c,
            '\0' | '/' | '\\' | '<' | '>' | ':' | '"' | '|' | '?' | '*'
        )
    }
    #[cfg(not(windows))]
    {
        matches!(c, '\0' | '/' | '\\')
    }
}

/// Tree model backing the workspace Explorer panel: filtered rows, expand/collapse,
/// grouping by name, rename/trash/new-file operations, watcher rescan, and recursive scan.
pub struct ExplorerModel {
    root: PathBuf,
    active: bool,
    excludes: Vec<String>,
    filter: ExplorerFilter,
    group_by_name: bool,
    tree: Option<Node>,
    rows: Vec<ExplorerRow>,
    expanded: BTreeSet<ExpandKey>,
    watched: BTreeSet<PathBuf>,
    pending_rescans: BTreeSet<PathBuf>,
    current_path: Option<PathBuf>,
    current_project_settings: bool,
    filter_changes: usize,
    row_insertions: usize,
    trash_handler: TrashHandler,
}

impl Default for ExplorerModel {
    fn default() -> Self {
        Self::new()
    }
}

impl ExplorerModel {
    pub fn new() -> Self {
        let excludes: Vec<String> = DEFAULT_EXCLUDES.iter().map(|s| (*s).to_owned()).collect();
        let filter = ExplorerFilter {
            excludes: excludes.clone(),
            all_files: false,
        };
        Self {
            root: PathBuf::new(),
            active: true,
            excludes,
            filter,
            group_by_name: false,
            tree: None,
            rows: Vec::new(),
            expanded: BTreeSet::new(),
            watched: BTreeSet::new(),
            pending_rescans: BTreeSet::new(),
            current_path: None,
            current_project_settings: false,
            filter_changes: 0,
            row_insertions: 0,
            trash_handler: Arc::new(|path: &Path| {
                trash::delete(path).map_err(|_| ExplorerOpError::TrashFailed)
            }),
        }
    }

    /// Replaces the trash handler used by [`Self::move_to_trash`].
    pub fn set_trash_handler(&mut self, handler: TrashHandler) {
        self.trash_handler = handler;
    }

    pub fn folder(&self) -> &Path {
        &self.root
    }

    pub fn set_folder(&mut self, folder: impl AsRef<Path>) {
        let cleaned = absolute_clean(folder.as_ref());
        if cleaned == self.root {
            return;
        }
        self.root = cleaned;
        self.expanded.clear();
        self.current_path = None;
        self.current_project_settings = false;
        self.reload();
    }

    pub fn clear_folder(&mut self) {
        self.set_folder(Path::new(""));
    }

    pub fn active(&self) -> bool {
        self.active
    }

    pub fn set_active(&mut self, active: bool) {
        if active == self.active {
            return;
        }
        self.active = active;
        self.reload();
    }

    pub fn excludes(&self) -> &[String] {
        &self.excludes
    }

    pub fn set_excludes(&mut self, excludes: Vec<String>) {
        if excludes == self.excludes {
            return;
        }
        self.excludes = excludes;
        self.filter.excludes = self
            .excludes
            .iter()
            .map(|p| p.trim())
            .filter(|p| !p.is_empty())
            .map(ToOwned::to_owned)
            .collect();
        self.rebuild();
        self.filter_changes += 1;
    }

    /// Applies `explorer.exclude` patterns read fresh from `settings`.
    pub fn apply_excludes_from_settings<S: SettingsStorage>(&mut self, settings: &Settings<S>) {
        self.set_excludes(settings.list(ids::EXPLORER_EXCLUDE));
    }

    /// Applies `explorer.exclude` patterns read fresh from `hub` for `window` (honoring project overrides).
    pub fn apply_excludes_from_hub(&mut self, hub: &Hub, window: WindowId) {
        self.set_excludes(hub.list(ids::EXPLORER_EXCLUDE, window));
    }

    pub fn all_files(&self) -> bool {
        self.filter.all_files
    }

    pub fn set_all_files(&mut self, all: bool) {
        if all == self.filter.all_files {
            return;
        }
        self.filter.all_files = all;
        self.rebuild();
        self.filter_changes += 1;
    }

    pub fn group_by_name(&self) -> bool {
        self.group_by_name
    }

    pub fn set_group_by_name(&mut self, group: bool) {
        if group == self.group_by_name {
            return;
        }
        self.group_by_name = group;
        self.rebuild();
        self.filter_changes += 1;
    }

    pub fn filter_change_count(&self) -> usize {
        self.filter_changes
    }

    pub fn row_insertion_count(&self) -> usize {
        self.row_insertions
    }

    pub fn rows(&self) -> &[ExplorerRow] {
        &self.rows
    }

    pub fn count(&self) -> usize {
        self.rows.len()
    }

    pub fn row_at(&self, row: usize) -> Option<&ExplorerRow> {
        self.rows.get(row)
    }

    pub fn row_of(&self, path: &Path) -> Option<usize> {
        if path.as_os_str().is_empty() {
            return None;
        }
        self.rows
            .iter()
            .position(|row| row.path == path && row.kind != ExplorerRowKind::ProjectSettings)
            .or_else(|| self.rows.iter().position(|row| row.path == path))
    }

    pub fn row_of_entry(&self, path: &Path, project_settings: bool) -> Option<usize> {
        if path.as_os_str().is_empty() {
            return None;
        }
        self.rows.iter().position(|row| {
            row.path == path && (row.kind == ExplorerRowKind::ProjectSettings) == project_settings
        })
    }

    pub fn current_row(&self) -> Option<usize> {
        self.current_path
            .as_deref()
            .and_then(|p| self.row_of_entry(p, self.current_project_settings))
    }

    pub fn current_path(&self) -> Option<&Path> {
        self.current_path.as_deref()
    }

    pub fn set_current_row(&mut self, row: Option<usize>) {
        match row.and_then(|r| self.rows.get(r)) {
            Some(entry) => {
                self.current_path = Some(entry.path.clone());
                self.current_project_settings = entry.kind == ExplorerRowKind::ProjectSettings;
            }
            None => {
                self.current_path = None;
                self.current_project_settings = false;
            }
        }
    }

    /// Collapses all expanded folders and file groups.
    pub fn collapse_all(&mut self) {
        if self.expanded.is_empty() {
            return;
        }
        self.expanded.clear();
        self.rebuild();
    }

    pub fn set_expanded(&mut self, row: usize, expanded: bool) {
        let Some(entry) = self.rows.get(row) else {
            return;
        };
        if !entry.expandable {
            return;
        }
        let key = if entry.kind == ExplorerRowKind::Folder {
            ExpandKey::Folder(entry.path.clone())
        } else {
            ExpandKey::Group(entry.path.clone())
        };
        if expanded == self.expanded.contains(&key) {
            return;
        }
        if expanded {
            self.expanded.insert(key);
        } else {
            self.expanded.remove(&key);
        }
        self.rebuild();
    }

    pub fn toggle(&mut self, row: usize) {
        if let Some(entry) = self.rows.get(row) {
            let next = !entry.expanded;
            self.set_expanded(row, next);
        }
    }

    /// Opens the folders and the group that hold `path` and makes it the current row. For a file
    /// that isn't shown, that is the nearest folder.
    pub fn reveal(&mut self, path: &Path) {
        let path = absolute_clean(path);
        if !path.starts_with(&self.root) {
            return;
        }
        let folders = path.ancestors().skip(1);
        let folders: Vec<&Path> = folders.take_while(|it| *it != self.root).collect();
        let keys = folders.iter().map(|it| ExpandKey::Folder(it.to_path_buf()));
        self.expanded.extend(keys);
        self.rebuild();
        if self.row_of(&path).is_none() {
            self.open_group_of(&path);
        }
        let mut places = std::iter::once(&*path).chain(folders);
        self.set_current_row(places.find_map(|place| self.row_of(place)));
    }

    fn open_group_of(&mut self, file: &Path) {
        let leads = self.rows.iter().filter(|row| {
            let is_group = row.expandable && row.kind != ExplorerRowKind::Folder;
            is_group && row.path.parent() == file.parent()
        });
        let leads: Vec<PathBuf> = leads.map(|row| row.path.clone()).collect();
        for lead in leads {
            let key = ExpandKey::Group(lead);
            let is_new = self.expanded.insert(key.clone());
            self.rebuild();
            if self.row_of(file).is_some() {
                return;
            }
            if is_new {
                self.expanded.remove(&key);
            }
        }
        self.rebuild();
    }

    /// Returns the destination folder for creating a file at `row`.
    pub fn folder_at(&self, row: Option<usize>) -> PathBuf {
        let Some(entry) = row.and_then(|r| self.rows.get(r)) else {
            return self.root.clone();
        };
        match entry.kind {
            ExplorerRowKind::Folder => entry.path.clone(),
            ExplorerRowKind::ProjectSettings => self.root.clone(),
            _ => entry
                .path
                .parent()
                .map(Path::to_path_buf)
                .unwrap_or_else(|| self.root.clone()),
        }
    }

    /// Validates `name` for a new file in `folder`, or for renaming `renaming` in `folder`.
    pub fn name_problem(
        &self,
        folder: &Path,
        name: &str,
        renaming: Option<&Path>,
    ) -> Option<NameProblem> {
        let trimmed = name.trim();
        if trimmed.is_empty() {
            return Some(NameProblem::Empty);
        }
        if trimmed == "." || trimmed == ".." {
            return Some(NameProblem::DotEntry);
        }
        if trimmed.chars().any(invalid_name_char) {
            return Some(NameProblem::InvalidCharacters);
        }
        let target = clean_path(&folder.join(trimmed));
        let same_file =
            |r| clean_path(r) == target || is_same_name_in_other_case(r, trimmed, folder);
        if target.exists() && !renaming.is_some_and(same_file) {
            return Some(NameProblem::AlreadyExists);
        }
        None
    }

    /// Renames `path` to `name` in the same folder, preserving selection and expanded folders.
    pub fn rename(&mut self, path: &Path, name: &str) -> Result<PathBuf, ExplorerOpError> {
        let clean_src = absolute_clean(path);
        let folder = clean_src
            .parent()
            .ok_or(ExplorerOpError::RenameFailed)?
            .to_path_buf();
        if let Some(problem) = self.name_problem(&folder, name, Some(&clean_src)) {
            return Err(ExplorerOpError::InvalidName(problem));
        }
        let target = clean_path(&folder.join(name.trim()));
        if target != clean_src && std::fs::rename(&clean_src, &target).is_err() {
            return Err(ExplorerOpError::RenameFailed);
        }

        self.remap_paths(&clean_src, &target);

        self.load_path(&folder);
        self.rebuild();
        Ok(target)
    }

    fn remap_paths(&mut self, clean_src: &Path, target: &Path) {
        let mut next_expanded = BTreeSet::new();
        for key in std::mem::take(&mut self.expanded) {
            let mapped = match key {
                ExpandKey::Folder(p) => {
                    if p == clean_src {
                        ExpandKey::Folder(target.to_path_buf())
                    } else if let Ok(tail) = p.strip_prefix(clean_src) {
                        ExpandKey::Folder(target.join(tail))
                    } else {
                        ExpandKey::Folder(p)
                    }
                }
                ExpandKey::Group(p) => {
                    if p == clean_src {
                        ExpandKey::Group(target.to_path_buf())
                    } else if let Ok(tail) = p.strip_prefix(clean_src) {
                        ExpandKey::Group(target.join(tail))
                    } else {
                        ExpandKey::Group(p)
                    }
                }
            };
            next_expanded.insert(mapped);
        }
        self.expanded = next_expanded;

        if !self.current_project_settings
            && let Some(cur) = &self.current_path
        {
            if *cur == clean_src {
                self.current_path = Some(target.to_path_buf());
            } else if let Ok(tail) = cur.strip_prefix(clean_src) {
                self.current_path = Some(target.join(tail));
            }
        }
    }

    fn expand_folder_ancestors(&mut self, folder: &Path) {
        if !folder.starts_with(&self.root) {
            return;
        }
        for ancestor in folder.ancestors() {
            if ancestor == self.root {
                break;
            }
            self.expanded
                .insert(ExpandKey::Folder(ancestor.to_path_buf()));
        }
    }

    /// Moves `path` to the trash and updates the tree rows.
    pub fn move_to_trash(&mut self, path: &Path) -> Result<(), ExplorerOpError> {
        let clean_src = absolute_clean(path);
        (self.trash_handler)(&clean_src)?;
        if let Some(parent) = clean_src.parent().map(Path::to_path_buf) {
            self.load_path(&parent);
        }
        self.rebuild();
        Ok(())
    }

    /// Creates a new untitled subtitle file in `folder`, `.hss` or ASS by its name, expanding `folder` and selecting the new file.
    pub fn new_subtitle_file(
        &mut self,
        folder: &Path,
        name: &str,
    ) -> Result<PathBuf, ExplorerOpError> {
        let clean_folder = absolute_clean(folder);
        if let Some(problem) = self.name_problem(&clean_folder, name, None) {
            return Err(ExplorerOpError::InvalidName(problem));
        }
        let target = clean_path(&clean_folder.join(name.trim()));
        let contents = empty_subtitles(&target).ok_or(ExplorerOpError::CreateFailed)?;
        self.write_new_file(&clean_folder, &target, &contents)
    }

    /// Creates any file in `folder`: a valid default subtitle skeleton for `.ass`/`.hss`, or an empty UTF-8 file otherwise.
    pub fn create_file(&mut self, folder: &Path, name: &str) -> Result<PathBuf, ExplorerOpError> {
        let clean_folder = absolute_clean(folder);
        if let Some(problem) = self.name_problem(&clean_folder, name, None) {
            return Err(ExplorerOpError::InvalidName(problem));
        }
        let target = clean_path(&clean_folder.join(name.trim()));
        let contents: Cow<'static, [u8]> = if is_subtitle_skeleton_path(&target) {
            empty_subtitles(&target).ok_or(ExplorerOpError::CreateFailed)?
        } else {
            Cow::Borrowed(b"")
        };
        self.write_new_file(&clean_folder, &target, &contents)
    }

    fn write_new_file(
        &mut self,
        clean_folder: &Path,
        target: &Path,
        contents: &[u8],
    ) -> Result<PathBuf, ExplorerOpError> {
        let mut file = OpenOptions::new()
            .write(true)
            .create_new(true)
            .open(target)
            .map_err(|err| {
                if err.kind() == std::io::ErrorKind::AlreadyExists {
                    ExplorerOpError::InvalidName(NameProblem::AlreadyExists)
                } else {
                    ExplorerOpError::CreateFailed
                }
            })?;
        if file
            .write_all(contents)
            .and_then(|()| file.flush())
            .is_err()
        {
            drop(file);
            let _ = std::fs::remove_file(target);
            return Err(ExplorerOpError::CreateFailed);
        }
        self.expand_folder_ancestors(clean_folder);
        self.load_path(clean_folder);
        self.current_path = Some(target.to_path_buf());
        self.current_project_settings = false;
        self.rebuild();
        Ok(target.to_path_buf())
    }

    /// Creates a new folder in `parent`, expanding `parent` and selecting the new folder.
    pub fn create_folder(&mut self, parent: &Path, name: &str) -> Result<PathBuf, ExplorerOpError> {
        let clean_parent = absolute_clean(parent);
        if let Some(problem) = self.name_problem(&clean_parent, name, None) {
            return Err(ExplorerOpError::InvalidName(problem));
        }
        let target = clean_path(&clean_parent.join(name.trim()));
        std::fs::create_dir(&target).map_err(|err| {
            if err.kind() == std::io::ErrorKind::AlreadyExists {
                ExplorerOpError::InvalidName(NameProblem::AlreadyExists)
            } else {
                ExplorerOpError::CreateFailed
            }
        })?;
        self.expand_folder_ancestors(&clean_parent);
        self.load_path(&clean_parent);
        self.current_path = Some(target.clone());
        self.current_project_settings = false;
        self.rebuild();
        Ok(target)
    }

    /// Copies a file or folder recursively into `dst_folder`, auto-disambiguating colliding names.
    pub fn copy_entry(
        &mut self,
        src: &Path,
        dst_folder: &Path,
    ) -> Result<PathBuf, ExplorerOpError> {
        let transfer = self.plan_copy(src, dst_folder)?;
        transfer.run()?;
        Ok(self.finish_transfer(&transfer))
    }

    pub fn plan_copy(
        &self,
        src: &Path,
        dst_folder: &Path,
    ) -> Result<EntryTransfer, ExplorerOpError> {
        let clean_src = absolute_clean(src);
        let clean_dst = absolute_clean(dst_folder);
        let meta = std::fs::symlink_metadata(&clean_src).map_err(|_| ExplorerOpError::NotFound)?;
        let file_type = meta.file_type();
        if file_type.is_symlink() || (!file_type.is_file() && !file_type.is_dir()) {
            return Err(ExplorerOpError::CopyFailed);
        }
        if !clean_dst.is_dir() {
            return Err(ExplorerOpError::CopyFailed);
        }
        let is_dir = file_type.is_dir();
        if is_dir && is_same_or_descendant(&clean_src, &clean_dst) {
            return Err(ExplorerOpError::IntoSelfOrDescendant);
        }
        let name = clean_src
            .file_name()
            .and_then(|n| n.to_str())
            .ok_or(ExplorerOpError::CopyFailed)?;
        let target = disambiguated_copy_target(&clean_dst, name, is_dir)
            .ok_or(ExplorerOpError::CopyFailed)?;
        Ok(EntryTransfer {
            source: clean_src,
            folder: clean_dst,
            target,
            file_type,
            moves: false,
        })
    }

    /// Moves a file or folder into `dst_folder`, rejecting moves into self/descendant or over an existing target.
    pub fn move_entry(
        &mut self,
        src: &Path,
        dst_folder: &Path,
    ) -> Result<PathBuf, ExplorerOpError> {
        let transfer = self.plan_move(src, dst_folder)?;
        transfer.run()?;
        Ok(self.finish_transfer(&transfer))
    }

    pub fn plan_move(
        &self,
        src: &Path,
        dst_folder: &Path,
    ) -> Result<EntryTransfer, ExplorerOpError> {
        let clean_src = absolute_clean(src);
        let clean_dst = absolute_clean(dst_folder);
        let meta = std::fs::symlink_metadata(&clean_src).map_err(|_| ExplorerOpError::NotFound)?;
        if !clean_dst.is_dir() {
            return Err(ExplorerOpError::MoveFailed);
        }
        let file_type = meta.file_type();
        let is_dir = file_type.is_dir();
        if is_dir && is_same_or_descendant(&clean_src, &clean_dst) {
            return Err(ExplorerOpError::IntoSelfOrDescendant);
        }
        let name = clean_src.file_name().ok_or(ExplorerOpError::MoveFailed)?;
        let target = clean_path(&clean_dst.join(name));
        if target != clean_src && std::fs::symlink_metadata(&target).is_ok() {
            return Err(ExplorerOpError::AlreadyExists);
        }
        Ok(EntryTransfer {
            source: clean_src,
            folder: clean_dst,
            target,
            file_type,
            moves: true,
        })
    }

    pub fn finish_transfer(&mut self, transfer: &EntryTransfer) -> PathBuf {
        let target = transfer.target.clone();
        if transfer.source == target {
            return target;
        }
        if transfer.moves {
            self.remap_paths(&transfer.source, &target);
            if let Some(src_parent) = transfer.source.parent() {
                self.load_path(src_parent);
            }
        }
        if target.starts_with(&self.root) {
            self.expand_folder_ancestors(&transfer.folder);
            self.load_path(&transfer.folder);
            self.current_path = Some(target.clone());
            self.current_project_settings = false;
        }
        self.rebuild();
        target
    }

    /// Reloads every loaded folder node from disk and rebuilds visible rows.
    pub fn refresh(&mut self) {
        let mut to_watch = Vec::new();
        if let Some(tree) = &mut self.tree {
            refresh_loaded_recursive(tree, true, &mut to_watch);
        }
        for path in to_watch {
            self.watched.insert(path);
        }
        self.rebuild();
    }

    /// Directories currently tracked by the explorer for filesystem watch updates.
    pub fn watched_paths(&self) -> &BTreeSet<PathBuf> {
        &self.watched
    }

    /// Removes `path` from the tracked watch set (useful when a watcher drops a path).
    pub fn unwatch_path(&mut self, path: &Path) -> bool {
        self.watched.remove(&absolute_clean(path))
    }

    /// Queues a watched directory for rescanning on the next [`Self::rescan_pending`] pass.
    pub fn notify_folder_changed(&mut self, path: &Path) {
        self.pending_rescans.insert(absolute_clean(path));
    }

    /// Processes queued directory-change notifications, propagating removed folders to their parent.
    pub fn rescan_pending(&mut self) {
        let mut reloads = std::mem::take(&mut self.pending_rescans);
        let snapshot: Vec<PathBuf> = reloads.iter().cloned().collect();
        for path in snapshot {
            if path.is_dir() {
                continue;
            }
            self.watched.remove(&path);
            if path != self.root
                && let Some(parent) = path.parent()
            {
                reloads.insert(parent.to_path_buf());
            }
        }
        for path in reloads {
            if path.is_dir() {
                self.load_path(&path);
            }
        }
        self.rebuild();
    }

    /// Recursively lists every shown file under the current root, sorted in natural order by relative path.
    pub fn scan_files(&self) -> Vec<ScannedFile> {
        let mut found = Vec::new();
        if !self.root.as_os_str().is_empty() && self.root.is_dir() {
            scan_folder(&self.root, &self.root, &self.filter, 0, &mut found);
            found.sort_by(|a, b| natural_cmp(&a.relative, &b.relative));
        }
        found
    }

    fn reload(&mut self) {
        self.watched.clear();
        self.pending_rescans.clear();
        self.tree = None;
        if self.active && !self.root.as_os_str().is_empty() && self.root.is_dir() {
            let name = self
                .root
                .file_name()
                .map(|n| n.to_string_lossy().into_owned())
                .unwrap_or_default();
            let mut root_node = Node {
                name,
                path: self.root.clone(),
                folder: true,
                hidden: false,
                loaded: false,
                project_settings: false,
                children: Vec::new(),
            };
            let mut watched = Vec::new();
            load_node(&mut root_node, true, &mut watched);
            for path in watched {
                self.watched.insert(path);
            }
            self.tree = Some(root_node);
        }
        self.rebuild();
    }

    fn load_path(&mut self, folder: &Path) {
        let clean = absolute_clean(folder);
        let mut watched = Vec::new();
        if let Some(tree) = &mut self.tree {
            let is_root = clean == self.root;
            if let Some(node) = find_node_mut(tree, &self.root, &clean)
                && node.loaded
            {
                load_node(node, is_root, &mut watched);
            }
        }
        for path in watched {
            self.watched.insert(path);
        }
    }

    fn rebuild(&mut self) {
        let mut rows = Vec::new();
        let mut newly_watched = Vec::new();
        if let Some(tree) = &mut self.tree {
            if tree.project_settings {
                rows.push(ExplorerRow {
                    path: self.root.join(PROJECT_FOLDER),
                    name: "Project settings".to_owned(),
                    kind: ExplorerRowKind::ProjectSettings,
                    depth: 0,
                    expandable: false,
                    expanded: false,
                });
            }
            append_folder(
                &mut rows,
                tree,
                0,
                &self.root,
                &self.filter,
                self.group_by_name,
                &self.expanded,
                &mut newly_watched,
            );
        }
        for path in newly_watched {
            self.watched.insert(path);
        }
        self.apply(rows);
    }

    fn apply(&mut self, rows: Vec<ExplorerRow>) {
        let previous_current = self.current_row();
        let old_len = self.rows.len();
        let same_place = |a: &ExplorerRow, b: &ExplorerRow| a.path == b.path && a.depth == b.depth;
        let mut head = 0usize;
        while head < old_len && head < rows.len() && same_place(&self.rows[head], &rows[head]) {
            head += 1;
        }
        let mut tail = 0usize;
        while tail < old_len - head
            && tail < rows.len() - head
            && same_place(&self.rows[old_len - 1 - tail], &rows[rows.len() - 1 - tail])
        {
            tail += 1;
        }
        let inserted = rows.len() - head - tail;
        if inserted > 0 {
            self.row_insertions += 1;
        }
        self.rows = rows;
        if let Some(cur_path) = &self.current_path
            && self
                .row_of_entry(cur_path, self.current_project_settings)
                .is_none()
        {
            let fallback = previous_current.and_then(|prev| {
                if self.rows.is_empty() {
                    None
                } else {
                    Some(prev.min(self.rows.len() - 1))
                }
            });
            match fallback.and_then(|idx| self.rows.get(idx)) {
                Some(entry) => {
                    self.current_path = Some(entry.path.clone());
                    self.current_project_settings = entry.kind == ExplorerRowKind::ProjectSettings;
                }
                None => {
                    self.current_path = None;
                    self.current_project_settings = false;
                }
            }
        }
    }
}

fn load_node(folder: &mut Node, at_root: bool, watched: &mut Vec<PathBuf>) {
    let mut old: BTreeMap<String, Node> = folder
        .children
        .drain(..)
        .map(|child| (child.name.clone(), child))
        .collect();
    folder.project_settings = false;
    let mut kept = Vec::new();
    if let Ok(entries) = std::fs::read_dir(&folder.path) {
        for entry in entries.flatten() {
            let name = entry.file_name().to_string_lossy().into_owned();
            let path = clean_path(&entry.path());
            let is_dir = std::fs::metadata(&path).is_ok_and(|m| m.is_dir());
            if at_root && is_dir && name == PROJECT_FOLDER {
                folder.project_settings = true;
            }
            let mut node = match old.remove(&name) {
                Some(existing) if existing.folder == is_dir => existing,
                _ => Node {
                    name: name.clone(),
                    path: path.clone(),
                    folder: is_dir,
                    hidden: false,
                    loaded: false,
                    project_settings: false,
                    children: Vec::new(),
                },
            };
            node.hidden = is_hidden_entry(&name, &path);
            kept.push(node);
        }
    }
    kept.sort_by(|a, b| {
        b.folder
            .cmp(&a.folder)
            .then_with(|| natural_cmp(&a.name, &b.name))
    });
    folder.children = kept;
    folder.loaded = true;
    watched.push(folder.path.clone());
}

fn refresh_loaded_recursive(folder: &mut Node, at_root: bool, watched: &mut Vec<PathBuf>) {
    if !folder.loaded {
        return;
    }
    load_node(folder, at_root, watched);
    for child in &mut folder.children {
        if child.folder {
            refresh_loaded_recursive(child, false, watched);
        }
    }
}

fn find_node_mut<'a>(
    root_node: &'a mut Node,
    root_path: &Path,
    target: &Path,
) -> Option<&'a mut Node> {
    if target == root_path {
        return Some(root_node);
    }
    let rel = target.strip_prefix(root_path).ok()?;
    let mut node = root_node;
    for comp in rel.components() {
        let part = comp.as_os_str().to_string_lossy();
        let idx = node.children.iter().position(|c| c.name == part)?;
        node = &mut node.children[idx];
    }
    Some(node)
}

#[allow(clippy::too_many_arguments)]
fn append_folder(
    rows: &mut Vec<ExplorerRow>,
    folder: &mut Node,
    depth: usize,
    root: &Path,
    filter: &ExplorerFilter,
    group_files: bool,
    expanded: &BTreeSet<ExpandKey>,
    watched: &mut Vec<PathBuf>,
) {
    let mut file_indices = Vec::new();
    for (idx, child) in folder.children.iter_mut().enumerate() {
        let rel = relative_slash(root, &child.path);
        if !child.folder {
            if file_shown(filter, &rel, &child.name, child.hidden) {
                file_indices.push(idx);
            }
            continue;
        }
        if !folder_shown(filter, &rel, &child.name, child.hidden) {
            continue;
        }
        let is_expanded = expanded.contains(&ExpandKey::Folder(child.path.clone()));
        rows.push(ExplorerRow {
            path: child.path.clone(),
            name: child.name.clone(),
            kind: ExplorerRowKind::Folder,
            depth,
            expandable: true,
            expanded: is_expanded,
        });
        if !is_expanded {
            continue;
        }
        if !child.loaded {
            load_node(child, false, watched);
        }
        append_folder(
            rows,
            child,
            depth + 1,
            root,
            filter,
            group_files,
            expanded,
            watched,
        );
    }

    if !group_files {
        for idx in file_indices {
            let file = &folder.children[idx];
            append_file(rows, file, depth, false, expanded);
        }
        return;
    }

    let names: Vec<&str> = file_indices
        .iter()
        .map(|&idx| folder.children[idx].name.as_str())
        .collect();
    let mut members_of: Vec<Vec<usize>> = vec![Vec::new(); file_indices.len()];
    let mut is_member = vec![false; file_indices.len()];
    for group in group_by_name(&names) {
        for &m in &group.members {
            is_member[m] = true;
        }
        members_of[group.lead] = group.members;
    }
    for (i, &child_idx) in file_indices.iter().enumerate() {
        if is_member[i] {
            continue;
        }
        let expandable = !members_of[i].is_empty();
        append_file(
            rows,
            &folder.children[child_idx],
            depth,
            expandable,
            expanded,
        );
        if !rows.last().is_some_and(|r| r.expanded) {
            continue;
        }
        for &member_pos in &members_of[i] {
            let member_file = &folder.children[file_indices[member_pos]];
            append_file(rows, member_file, depth + 1, false, expanded);
        }
    }
}

fn append_file(
    rows: &mut Vec<ExplorerRow>,
    file: &Node,
    depth: usize,
    expandable: bool,
    expanded: &BTreeSet<ExpandKey>,
) {
    let is_expanded = expandable && expanded.contains(&ExpandKey::Group(file.path.clone()));
    rows.push(ExplorerRow {
        path: file.path.clone(),
        name: file.name.clone(),
        kind: ExplorerRowKind::from_file_kind(classify(&file.name)),
        depth,
        expandable,
        expanded: is_expanded,
    });
}

fn scan_folder(
    root: &Path,
    folder: &Path,
    filter: &ExplorerFilter,
    depth: usize,
    out: &mut Vec<ScannedFile>,
) {
    if depth > MAX_SCAN_DEPTH {
        return;
    }
    let Ok(entries) = std::fs::read_dir(folder) else {
        return;
    };
    for entry in entries.flatten() {
        let path = clean_path(&entry.path());
        let name = entry.file_name().to_string_lossy().into_owned();
        let rel = relative_slash(root, &path);
        let hidden = is_hidden_entry(&name, &path);
        let Ok(sym_meta) = std::fs::symlink_metadata(&path) else {
            continue;
        };
        let is_symlink = sym_meta.file_type().is_symlink();
        let is_dir = std::fs::metadata(&path).is_ok_and(|m| m.is_dir());
        if is_dir {
            if folder == root && name == PROJECT_FOLDER {
                continue;
            }
            if !is_symlink && folder_shown(filter, &rel, &name, hidden) {
                scan_folder(root, &path, filter, depth + 1, out);
            }
            continue;
        }
        if !file_shown(filter, &rel, &name, hidden) {
            continue;
        }
        out.push(ScannedFile {
            kind: classify(&name),
            path,
            relative: rel,
            name,
        });
    }
}

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicU64, Ordering};

    use super::*;

    #[test]
    fn explorer_excludes_apply_from_settings_and_project_overrides() {
        use hikari_settings::{
            Defaults, Hub, MemoryStorage, SettingValue, Settings, SettingsStorage, WindowId,
            find_setting, ids,
        };

        static EXCLUDE_SEQ: AtomicU64 = AtomicU64::new(0);
        let root = std::env::temp_dir().join(format!(
            "hikari-explorer-excludes-test-{}-{}",
            std::process::id(),
            EXCLUDE_SEQ.fetch_add(1, Ordering::Relaxed)
        ));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        std::fs::write(root.join("ep01.ass"), b"").unwrap();
        std::fs::write(root.join("ep01.bak.ass"), b"").unwrap();
        std::fs::write(root.join("ep01.lwi"), b"").unwrap();

        let mut model = ExplorerModel::new();
        model.set_folder(&root);
        let mut settings = Settings::with_defaults(MemoryStorage::default(), Defaults::default());
        settings
            .set(ids::EXPLORER_EXCLUDE, vec!["*.bak.ass".to_owned()])
            .unwrap();
        model.apply_excludes_from_settings(&settings);
        let visible_names = |m: &ExplorerModel| -> Vec<String> {
            m.rows().iter().map(|r| r.name.clone()).collect()
        };
        assert_eq!(visible_names(&model), vec!["ep01.ass".to_owned()]);

        let mut hub = Hub::new(Defaults::default());
        let w = WindowId(1);
        hub.open_window(w, None, false);
        let def = find_setting(ids::EXPLORER_EXCLUDE).expect("explorer.exclude def");
        let mut proj = MemoryStorage::default();
        proj.write(def, SettingValue::List(vec!["ep01.ass".to_owned()]));
        hub.set_project(w, Some(proj));
        model.apply_excludes_from_hub(&hub, w);
        assert_eq!(visible_names(&model), vec!["ep01.bak.ass".to_owned()]);

        hub.set_project(w, None);
        model.apply_excludes_from_hub(&hub, w);
        assert_eq!(
            visible_names(&model),
            vec!["ep01.ass".to_owned(), "ep01.bak.ass".to_owned()]
        );

        let _ = std::fs::remove_dir_all(&root);
    }

    #[test]
    fn a_new_hss_file_holds_a_source_file_and_an_ass_file_the_default_script() {
        let root =
            std::env::temp_dir().join(format!("hikari-explorer-new-file-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&root);
        std::fs::create_dir_all(&root).unwrap();
        let mut model = ExplorerModel::new();
        model.set_folder(&root);
        let mut created = |name: &str| {
            let path = model.new_subtitle_file(&root, name).unwrap();
            std::fs::read(path).unwrap()
        };

        assert_eq!(created("ep01.ass"), hikari_document::DEFAULT_ASS_SCRIPT);
        let seeds = ["ep02.hss", "ep03.HSS"].map(|name| {
            let parsed = hikari_hss::parse_hss(&created(name));
            assert_eq!(parsed.diagnostics, [], "{name}");
            assert!(!parsed.document.is_read_only(), "{name}");
            assert_eq!(parsed.document.header.title, None);
            assert_eq!(parsed.document.header.playres, Some((1280, 720)));
            let lines = parsed.document.blocks.iter();
            let lines = lines.filter(|b| matches!(b, hikari_hss::HssBlock::Line(_)));
            assert_eq!(lines.count(), 1, "{name}");
            parsed.document.header.seed
        });
        assert_ne!(seeds[0], seeds[1]);

        let _ = std::fs::remove_dir_all(&root);
    }

    #[cfg(unix)]
    #[test]
    fn copy_entry_and_cross_device_move_refuse_symlinks_without_data_loss() {
        use std::os::unix::fs::symlink;

        let root = std::env::temp_dir().join(format!(
            "hikari-explorer-symlink-safety-{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&root);
        let outside = root.join("outside.txt");
        let project = root.join("project");
        let dest = project.join("dest");
        let src_dir = project.join("src_dir");
        std::fs::create_dir_all(&dest).unwrap();
        std::fs::create_dir_all(&src_dir).unwrap();
        std::fs::write(&outside, b"secret").unwrap();
        std::fs::write(src_dir.join("real.ass"), b"keep").unwrap();

        let top_link = project.join("link.ass");
        symlink(&outside, &top_link).unwrap();
        let nested_link = src_dir.join("nested.ass");
        symlink(&outside, &nested_link).unwrap();

        let mut model = ExplorerModel::new();
        model.set_folder(&project);

        assert_eq!(
            model.copy_entry(&top_link, &dest),
            Err(ExplorerOpError::CopyFailed)
        );
        assert!(!dest.join("link.ass").exists());

        let top_meta = std::fs::symlink_metadata(&top_link).unwrap();
        assert_eq!(
            cross_device_move(&top_link, &dest.join("link.ass"), top_meta.file_type()),
            Err(ExplorerOpError::MoveFailed)
        );
        assert!(std::fs::symlink_metadata(&top_link).is_ok());
        assert!(!dest.join("link.ass").exists());

        let dir_meta = std::fs::symlink_metadata(&src_dir).unwrap();
        let dir_target = dest.join("src_dir");
        assert_eq!(
            cross_device_move(&src_dir, &dir_target, dir_meta.file_type()),
            Err(ExplorerOpError::MoveFailed)
        );
        assert!(src_dir.join("real.ass").is_file());
        assert!(std::fs::symlink_metadata(&nested_link).is_ok());
        assert!(!dir_target.exists());

        let _ = std::fs::remove_dir_all(&root);
    }
}
