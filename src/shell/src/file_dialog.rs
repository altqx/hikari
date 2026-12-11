use std::borrow::Cow;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::{App, BorrowAppContext, Global, PathPromptOptions, SharedString};
use hikari_i18n::I18n;
use hikari_settings::{FileStore, WindowId, ids};

/// Extension filter presented in a native file dialog.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct FileFilter {
    pub label_ftl: Cow<'static, str>,
    pub extensions: Vec<Cow<'static, str>>,
}

impl FileFilter {
    pub fn new(
        label_ftl: impl Into<Cow<'static, str>>,
        extensions: impl IntoIterator<Item = impl Into<Cow<'static, str>>>,
    ) -> Self {
        Self {
            label_ftl: label_ftl.into(),
            extensions: extensions.into_iter().map(Into::into).collect(),
        }
    }

    pub fn is_wildcard(&self) -> bool {
        self.extensions.is_empty() || self.extensions.iter().any(|e| e == "*")
    }

    pub fn matches(&self, path: &Path) -> bool {
        if self.is_wildcard() {
            return true;
        }
        let Some(ext) = path.extension().and_then(|e| e.to_str()) else {
            return false;
        };
        self.extensions
            .iter()
            .any(|cand| cand.eq_ignore_ascii_case(ext))
    }

    pub fn localized_label<'a>(&'a self, i18n: &'a I18n) -> Cow<'a, str> {
        i18n.get(self.label_ftl.as_ref())
    }
}

pub fn all_files_filter() -> FileFilter {
    FileFilter::new("documents-all-files", ["*"])
}

pub fn subtitles_filters() -> Vec<FileFilter> {
    vec![
        FileFilter::new(
            "documents-subtitles-ass-ssa-srt-sub",
            ["ass", "ssa", "srt", "sub", "txt", "mpl"],
        ),
        FileFilter::new(
            "documents-word-timed-lyrics-lrc-krc",
            ["lrc", "krc", "qrc", "ttml"],
        ),
        FileFilter::new("documents-youtube-timed-text-ytt-srv3", ["ytt", "srv3"]),
        FileFilter::new(
            "documents-videos-with-embedded-subtitles-mkv",
            ["mkv", "ogm"],
        ),
        all_files_filter(),
    ]
}

pub fn lyrics_filters() -> Vec<FileFilter> {
    vec![
        FileFilter::new(
            "documents-lyrics-lrc-krc-qrc-ttml",
            ["lrc", "krc", "qrc", "ttml"],
        ),
        all_files_filter(),
    ]
}

pub fn text_filters() -> Vec<FileFilter> {
    vec![
        FileFilter::new("documents-text-files-txt", ["txt"]),
        all_files_filter(),
    ]
}

/// Logical file-dialog bucket used to remember and restore the last visited folder.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum FileDialogRole {
    Subtitles,
    Video,
    Audio,
    Keyframes,
    Timecodes,
    Project,
    Session,
    AutomationScript,
    FontCollector,
    StyleCatalog,
    Export,
    Custom(&'static str),
}

impl FileDialogRole {
    pub const fn key(self) -> &'static str {
        match self {
            Self::Subtitles => "subtitles",
            Self::Video => "video",
            Self::Audio => "audio",
            Self::Keyframes => "keyframes",
            Self::Timecodes => "timecodes",
            Self::Project => "project",
            Self::Session => "session",
            Self::AutomationScript => "automationScript",
            Self::FontCollector => "fontCollector",
            Self::StyleCatalog => "styleCatalog",
            Self::Export => "export",
            Self::Custom(name) => name,
        }
    }

    /// Matching `hikari-settings` recent-list or last-path setting ID, if one exists.
    pub const fn settings_hint_id(self) -> Option<&'static str> {
        match self {
            Self::Subtitles | Self::Export => Some(ids::RECENT_SUBTITLES),
            Self::Video => Some(ids::RECENT_VIDEO),
            Self::Audio => Some(ids::RECENT_AUDIO),
            Self::Keyframes => Some(ids::RECENT_KEYFRAMES),
            Self::Timecodes => Some(ids::RECENT_TIMECODES),
            Self::Project => Some(ids::RECENT_PROJECTS),
            Self::AutomationScript => Some(ids::AUTOMATION_LAST_SCRIPT),
            Self::FontCollector => Some(ids::FONT_COLLECTOR_DIRECTORY),
            Self::StyleCatalog => Some(ids::STYLES_LAST_CATALOG),
            Self::Session | Self::Custom(_) => None,
        }
    }

    const fn settings_hint_is_list(self) -> bool {
        matches!(
            self,
            Self::Subtitles
                | Self::Export
                | Self::Video
                | Self::Audio
                | Self::Keyframes
                | Self::Timecodes
                | Self::Project
        )
    }

    const fn settings_hint_is_dir(self) -> bool {
        matches!(self, Self::FontCollector)
    }
}

/// Per-role memory of the last directory visited by native file dialogs.
#[derive(Debug, Clone, Default)]
pub struct LastDirMemory {
    dirs: HashMap<String, PathBuf>,
}

impl Global for LastDirMemory {}

impl LastDirMemory {
    pub fn new() -> Self {
        Self::default()
    }

    pub fn directory_for(&self, role: FileDialogRole) -> Option<&Path> {
        self.dirs.get(role.key()).map(PathBuf::as_path)
    }

    pub fn remember_directory(&mut self, role: FileDialogRole, dir: impl Into<PathBuf>) {
        let dir = dir.into();
        if !dir.as_os_str().is_empty() {
            self.dirs.insert(role.key().to_owned(), dir);
        }
    }

    /// Records the parent directory of a chosen file (or `chosen` itself when `is_directory` is true).
    pub fn remember_chosen(&mut self, role: FileDialogRole, chosen: &Path, is_directory: bool) {
        if chosen.as_os_str().is_empty() {
            return;
        }
        let target = if is_directory {
            chosen.to_path_buf()
        } else if let Some(parent) = chosen.parent()
            && !parent.as_os_str().is_empty()
        {
            parent.to_path_buf()
        } else {
            return;
        };
        self.dirs.insert(role.key().to_owned(), target);
    }

    /// Resolves the initial folder: explicit override -> in-memory role -> persisted settings hint -> fallback doc dir -> cwd.
    pub fn resolve(
        &self,
        role: FileDialogRole,
        explicit: Option<&Path>,
        fallback_document: Option<&Path>,
        settings: Option<&FileStore>,
        window: WindowId,
    ) -> PathBuf {
        if let Some(dir) = explicit
            && !dir.as_os_str().is_empty()
        {
            return dir.to_path_buf();
        }
        if let Some(dir) = self.directory_for(role) {
            return dir.to_path_buf();
        }
        if let Some(store) = settings
            && let Some(id) = role.settings_hint_id()
            && let Some(dir) = dir_from_settings(store, window, role, id)
        {
            return dir;
        }
        if let Some(doc) = fallback_document
            && let Some(parent) = doc.parent()
            && !parent.as_os_str().is_empty()
        {
            return parent.to_path_buf();
        }
        std::env::current_dir().unwrap_or_else(|_| PathBuf::from("."))
    }
}

fn dir_from_settings(
    store: &FileStore,
    window: WindowId,
    role: FileDialogRole,
    id: &str,
) -> Option<PathBuf> {
    let raw = if role.settings_hint_is_list() {
        store.list(id, window).into_iter().next()?
    } else {
        store.text(id, window)
    };
    if raw.trim().is_empty() {
        return None;
    }
    let path = PathBuf::from(raw);
    if role.settings_hint_is_dir() {
        Some(path)
    } else {
        path.parent()
            .filter(|p| !p.as_os_str().is_empty())
            .map(Path::to_path_buf)
    }
}

#[derive(Debug, Clone)]
pub struct OpenFileRequest {
    pub role: FileDialogRole,
    pub prompt_ftl: Cow<'static, str>,
    pub filters: Vec<FileFilter>,
    pub multiple: bool,
    pub initial_dir: Option<PathBuf>,
}

#[derive(Debug, Clone)]
pub struct OpenFolderRequest {
    pub role: FileDialogRole,
    pub prompt_ftl: Cow<'static, str>,
    pub multiple: bool,
    pub initial_dir: Option<PathBuf>,
}

#[derive(Debug, Clone)]
pub struct SaveFileRequest {
    pub role: FileDialogRole,
    pub prompt_ftl: Cow<'static, str>,
    pub filters: Vec<FileFilter>,
    pub suggested_name: Option<String>,
    pub default_extension: Option<String>,
    pub initial_dir: Option<PathBuf>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub enum FileDialogOutcome {
    Selected(Vec<PathBuf>),
    Cancelled,
    Error(String),
}

/// Appends `default_ext` (or the first non-wildcard filter extension) if `path` has no extension.
pub fn ensure_default_extension(
    mut path: PathBuf,
    filters: &[FileFilter],
    default_ext: Option<&str>,
) -> PathBuf {
    if path.extension().is_some() {
        return path;
    }
    let ext = default_ext.filter(|e| !e.is_empty()).or_else(|| {
        filters
            .iter()
            .flat_map(|f| f.extensions.iter())
            .map(Cow::as_ref)
            .find(|e| !e.is_empty() && *e != "*")
    });
    if let Some(ext) = ext {
        let trimmed = ext.trim_start_matches('.');
        if !trimmed.is_empty() {
            path.set_extension(trimmed);
        }
    }
    path
}

/// Keeps only paths matching at least one filter (or all paths if filters are empty or include a wildcard).
pub fn filter_matching_paths(paths: Vec<PathBuf>, filters: &[FileFilter]) -> Vec<PathBuf> {
    if filters.is_empty() || filters.iter().any(FileFilter::is_wildcard) {
        return paths;
    }
    paths
        .into_iter()
        .filter(|p| filters.iter().any(|f| f.matches(p)))
        .collect()
}

pub type FileDialogCallback = Box<dyn FnOnce(FileDialogOutcome, &mut App) + 'static>;

/// Platform/test seam for opening native file and directory dialogs.
pub trait FileDialogBackend: Send + Sync + 'static {
    fn open_files(
        &self,
        request: OpenFileRequest,
        initial_dir: PathBuf,
        prompt: SharedString,
        cx: &mut App,
        on_done: FileDialogCallback,
    );

    fn open_folders(
        &self,
        request: OpenFolderRequest,
        initial_dir: PathBuf,
        prompt: SharedString,
        cx: &mut App,
        on_done: FileDialogCallback,
    );

    fn save_file(
        &self,
        request: SaveFileRequest,
        initial_dir: PathBuf,
        prompt: SharedString,
        cx: &mut App,
        on_done: FileDialogCallback,
    );
}

/// Default backend using GPUI's `prompt_for_paths` and `prompt_for_new_path`.
#[derive(Debug, Default)]
pub struct GpuiFileDialogBackend;

impl FileDialogBackend for GpuiFileDialogBackend {
    fn open_files(
        &self,
        request: OpenFileRequest,
        _initial_dir: PathBuf,
        prompt: SharedString,
        cx: &mut App,
        on_done: FileDialogCallback,
    ) {
        // GPUI's PathPromptOptions does not expose extension filters or an initial open directory yet.
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: request.multiple,
            prompt: Some(prompt),
        });
        let filters = request.filters;
        let role = request.role;
        cx.spawn(async move |cx| {
            let outcome = match receiver.await {
                Ok(Ok(Some(paths))) if !paths.is_empty() => {
                    let matched = filter_matching_paths(paths, &filters);
                    if matched.is_empty() {
                        FileDialogOutcome::Cancelled
                    } else {
                        FileDialogOutcome::Selected(matched)
                    }
                }
                Ok(Ok(_)) => FileDialogOutcome::Cancelled,
                Ok(Err(err)) => FileDialogOutcome::Error(err.to_string()),
                Err(_) => FileDialogOutcome::Cancelled,
            };
            cx.update(|cx| {
                if let FileDialogOutcome::Selected(ref paths) = outcome
                    && let Some(first) = paths.first()
                    && cx.has_global::<LastDirMemory>()
                {
                    cx.update_global::<LastDirMemory, _>(|mem, _| {
                        mem.remember_chosen(role, first, false);
                    });
                }
                on_done(outcome, cx);
            });
        })
        .detach();
    }

    fn open_folders(
        &self,
        request: OpenFolderRequest,
        _initial_dir: PathBuf,
        prompt: SharedString,
        cx: &mut App,
        on_done: FileDialogCallback,
    ) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: request.multiple,
            prompt: Some(prompt),
        });
        let role = request.role;
        cx.spawn(async move |cx| {
            let outcome = match receiver.await {
                Ok(Ok(Some(paths))) if !paths.is_empty() => FileDialogOutcome::Selected(paths),
                Ok(Ok(_)) => FileDialogOutcome::Cancelled,
                Ok(Err(err)) => FileDialogOutcome::Error(err.to_string()),
                Err(_) => FileDialogOutcome::Cancelled,
            };
            cx.update(|cx| {
                if let FileDialogOutcome::Selected(ref paths) = outcome
                    && let Some(first) = paths.first()
                    && cx.has_global::<LastDirMemory>()
                {
                    cx.update_global::<LastDirMemory, _>(|mem, _| {
                        mem.remember_chosen(role, first, true);
                    });
                }
                on_done(outcome, cx);
            });
        })
        .detach();
    }

    fn save_file(
        &self,
        request: SaveFileRequest,
        initial_dir: PathBuf,
        _prompt: SharedString,
        cx: &mut App,
        on_done: FileDialogCallback,
    ) {
        let receiver = cx.prompt_for_new_path(&initial_dir, request.suggested_name.as_deref());
        let filters = request.filters;
        let default_ext = request.default_extension;
        let role = request.role;
        cx.spawn(async move |cx| {
            let outcome = match receiver.await {
                Ok(Ok(Some(path))) => {
                    let final_path =
                        ensure_default_extension(path, &filters, default_ext.as_deref());
                    FileDialogOutcome::Selected(vec![final_path])
                }
                Ok(Ok(None)) => FileDialogOutcome::Cancelled,
                Ok(Err(err)) => FileDialogOutcome::Error(err.to_string()),
                Err(_) => FileDialogOutcome::Cancelled,
            };
            cx.update(|cx| {
                if let FileDialogOutcome::Selected(ref paths) = outcome
                    && let Some(first) = paths.first()
                    && cx.has_global::<LastDirMemory>()
                {
                    cx.update_global::<LastDirMemory, _>(|mem, _| {
                        mem.remember_chosen(role, first, false);
                    });
                }
                on_done(outcome, cx);
            });
        })
        .detach();
    }
}

/// High-level file dialog service wiring [`LastDirMemory`], [`I18n`], and [`FileDialogBackend`].
pub struct FileDialogService {
    backend: Arc<dyn FileDialogBackend>,
}

impl Global for FileDialogService {}

impl Default for FileDialogService {
    fn default() -> Self {
        Self::new(Arc::new(GpuiFileDialogBackend))
    }
}

impl FileDialogService {
    pub fn new(backend: Arc<dyn FileDialogBackend>) -> Self {
        Self { backend }
    }

    pub fn backend(&self) -> &Arc<dyn FileDialogBackend> {
        &self.backend
    }
}
