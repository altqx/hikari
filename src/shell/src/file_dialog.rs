use std::borrow::Cow;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::{App, BorrowAppContext, Global, PathPromptOptions, SharedString};
use hikari_i18n::{FluentArgs, I18n};
use hikari_settings::{FileStore, WindowId, ids};

use crate::SettingsHandle;
use crate::launch::parse_file_url;

pub const VIDEO_EXTENSIONS: [&str; 18] = [
    "mkv", "mp4", "avi", "mov", "webm", "ts", "m2ts", "wmv", "y4m", "m4v", "flv", "ogm", "asf",
    "rmvb", "rm", "3gp", "mpg", "mpeg",
];

pub const AUDIO_EXTENSIONS: [&str; 14] = [
    "wav", "w64", "flac", "ac3", "aac", "ogg", "opus", "mp3", "mp4", "m4a", "mka", "mkv", "webm",
    "avi",
];

pub fn is_video_extension(extension: &str) -> bool {
    VIDEO_EXTENSIONS
        .iter()
        .any(|cand| cand.eq_ignore_ascii_case(extension))
}

pub fn video_file_patterns() -> String {
    VIDEO_EXTENSIONS
        .iter()
        .map(|ext| format!("*.{ext}"))
        .collect::<Vec<_>>()
        .join(" ")
}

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

    pub fn patterns(&self) -> String {
        if self.is_wildcard() {
            return "*".to_owned();
        }
        self.extensions
            .iter()
            .map(|ext| format!("*.{ext}"))
            .collect::<Vec<_>>()
            .join(" ")
    }

    pub fn formatted_name_filter(&self, i18n: &I18n) -> String {
        let patterns = self.patterns();
        if self.label_ftl.as_ref() == "video-video-f9356318"
            || self.label_ftl.as_ref() == "documents-subtitle-file"
        {
            let mut args = FluentArgs::new();
            args.set("arg1", patterns);
            return i18n.format(self.label_ftl.as_ref(), &args);
        }
        let label = self.localized_label(i18n);
        if label.contains('(') {
            label.into_owned()
        } else {
            format!("{label} ({patterns})")
        }
    }
}

pub fn all_files_filter() -> FileFilter {
    FileFilter::new("documents-all-files", ["*"])
}

pub fn audio_filters() -> Vec<FileFilter> {
    vec![
        FileFilter::new("audio-audio-and-video-files", AUDIO_EXTENSIONS),
        FileFilter::new("audio-all-files", ["*"]),
    ]
}

pub fn video_filters() -> Vec<FileFilter> {
    vec![
        FileFilter::new("video-video-f9356318", VIDEO_EXTENSIONS),
        FileFilter::new("video-all-files", ["*"]),
    ]
}

pub fn keyframes_filters() -> Vec<FileFilter> {
    vec![
        FileFilter::new(
            "session-keyframes-file-txt-pass-stats",
            ["txt", "pass", "stats", "log"],
        ),
        all_files_filter(),
    ]
}

pub fn timecodes_filters() -> Vec<FileFilter> {
    vec![
        FileFilter::new("session-timecodes-file-txt", ["txt"]),
        all_files_filter(),
    ]
}

pub fn session_load_filters() -> Vec<FileFilter> {
    vec![
        FileFilter::new("session-sessions-hksession-kls", ["hksession", "kls"]),
        FileFilter::new("session-all-files", ["*"]),
    ]
}

pub fn session_save_filters() -> Vec<FileFilter> {
    vec![FileFilter::new("session-sessions-hksession", ["hksession"])]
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

    /// Records the parent directory of a chosen file (or `chosen` itself when `is_directory` is true)
    /// and persists it into `workspace.pickerFolders` in `settings`.
    pub fn remember_chosen_in_settings(
        &mut self,
        role: FileDialogRole,
        chosen: &Path,
        is_directory: bool,
        settings: &mut FileStore,
        window: WindowId,
    ) {
        self.remember_chosen(role, chosen, is_directory);
        let Some(dir) = self.directory_for(role) else {
            return;
        };
        let rows = settings.list(ids::WORKSPACE_PICKER_FOLDERS, window);
        let _ = settings.set(
            ids::WORKSPACE_PICKER_FOLDERS,
            with_picker_folder(rows, role.key(), dir),
        );
    }

    pub fn picker_folder_from_settings(
        store: &FileStore,
        window: WindowId,
        role: FileDialogRole,
    ) -> Option<PathBuf> {
        picker_folder(
            &store.list(ids::WORKSPACE_PICKER_FOLDERS, window),
            role.key(),
        )
    }

    /// Resolves the initial folder: explicit override -> in-memory role -> persisted picker folder -> settings hint -> fallback doc dir -> cwd.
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
            && let Some(dir) = Self::picker_folder_from_settings(store, window, role)
        {
            return dir;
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

pub fn path_to_file_url(path: &Path) -> String {
    let raw = path.to_string_lossy().replace('\\', "/");
    let mut encoded = String::with_capacity(raw.len() + 8);
    if raw.starts_with('/') {
        encoded.push_str("file://");
    } else {
        encoded.push_str("file:///");
    }
    for byte in raw.bytes() {
        let keep =
            byte.is_ascii_alphanumeric() || matches!(byte, b'/' | b'-' | b'_' | b'.' | b'~' | b':');
        if keep {
            encoded.push(char::from(byte));
        } else {
            use std::fmt::Write as _;
            let _ = write!(encoded, "%{byte:02X}");
        }
    }
    encoded
}

/// Finds `kind`'s folder among qt-final's `workspace.pickerFolders` rows (`<kind>\t<folder url>`).
pub fn picker_folder(rows: &[String], kind: &str) -> Option<PathBuf> {
    let prefix = format!("{kind}\t");
    rows.iter().find_map(|row| {
        let raw = row.strip_prefix(&prefix)?;
        parse_picker_folder_value(raw)
    })
}

/// Replaces `kind`'s row in `workspace.pickerFolders` with `folder`, keeping the other kinds.
pub fn with_picker_folder(rows: Vec<String>, kind: &str, folder: &Path) -> Vec<String> {
    let prefix = format!("{kind}\t");
    let mut rows: Vec<String> = rows
        .into_iter()
        .filter(|row| !row.starts_with(&prefix))
        .collect();
    rows.push(format!("{prefix}{}", path_to_file_url(folder)));
    rows
}

/// Folder a picker for `role` starts in: `explicit`, else this run's last folder, else the persisted picker folder.
pub fn picker_start_folder(
    role: FileDialogRole,
    explicit: Option<&Path>,
    cx: &App,
) -> Option<PathBuf> {
    if let Some(dir) = explicit.filter(|d| !d.as_os_str().is_empty()) {
        return Some(dir.to_path_buf());
    }
    if let Some(dir) = cx
        .try_global::<LastDirMemory>()
        .and_then(|mem| mem.directory_for(role))
    {
        return Some(dir.to_path_buf());
    }
    let settings = cx.try_global::<SettingsHandle>()?.0.read(cx);
    picker_folder(
        &settings.list(ids::WORKSPACE_PICKER_FOLDERS, WindowId(0)),
        role.key(),
    )
}

/// Remembers the folder of `chosen` (or `chosen` itself for folders) for `role`, in memory and in `workspace.pickerFolders`.
pub fn remember_picker_folder(
    role: FileDialogRole,
    chosen: &Path,
    is_directory: bool,
    cx: &mut App,
) {
    if !cx.has_global::<LastDirMemory>() {
        cx.set_global(LastDirMemory::new());
    }
    let folder = cx.update_global::<LastDirMemory, _>(|mem, _| {
        mem.remember_chosen(role, chosen, is_directory);
        mem.directory_for(role).map(Path::to_path_buf)
    });
    let (Some(folder), Some(settings)) = (
        folder,
        cx.try_global::<SettingsHandle>().map(|h| h.0.clone()),
    ) else {
        return;
    };
    settings.update(cx, |settings, cx| {
        let rows = settings.list(ids::WORKSPACE_PICKER_FOLDERS, WindowId(0));
        let _ = settings.set(
            ids::WORKSPACE_PICKER_FOLDERS,
            with_picker_folder(rows, role.key(), &folder),
            cx,
        );
    });
}

fn parse_picker_folder_value(raw: &str) -> Option<PathBuf> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    if let Some(parsed) = parse_file_url(trimmed) {
        return Some(parsed);
    }
    Some(PathBuf::from(trimmed))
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

fn remember_outcome(role: FileDialogRole, outcome: &FileDialogOutcome, is_dir: bool, cx: &mut App) {
    if let FileDialogOutcome::Selected(paths) = outcome
        && let Some(first) = paths.first()
    {
        remember_picker_folder(role, first, is_dir, cx);
    }
}

/// Default backend: the platform's own dialogs through GPUI's `prompt_for_paths` and `prompt_for_new_path`.
#[derive(Debug, Default)]
pub struct GpuiFileDialogBackend;

impl FileDialogBackend for GpuiFileDialogBackend {
    fn open_files(
        &self,
        request: OpenFileRequest,
        _initial_dir: PathBuf,
        _prompt: SharedString,
        cx: &mut App,
        on_done: FileDialogCallback,
    ) {
        // GPUI's PathPromptOptions carries no title, name filters or start folder.
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: true,
            directories: false,
            multiple: request.multiple,
            prompt: None,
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
                remember_outcome(role, &outcome, false, cx);
                on_done(outcome, cx);
            });
        })
        .detach();
    }

    fn open_folders(
        &self,
        request: OpenFolderRequest,
        _initial_dir: PathBuf,
        _prompt: SharedString,
        cx: &mut App,
        on_done: FileDialogCallback,
    ) {
        let receiver = cx.prompt_for_paths(PathPromptOptions {
            files: false,
            directories: true,
            multiple: request.multiple,
            prompt: None,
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
                remember_outcome(role, &outcome, true, cx);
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
        let start = picker_start_folder(request.role, Some(&initial_dir), cx)
            .or_else(|| std::env::current_dir().ok())
            .unwrap_or_default();
        let receiver = cx.prompt_for_new_path(&start, request.suggested_name.as_deref());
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
                remember_outcome(role, &outcome, false, cx);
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
