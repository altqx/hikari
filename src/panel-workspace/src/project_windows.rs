use std::collections::{BTreeMap, HashMap, HashSet};
use std::fs;
use std::io::Read as _;
use std::path::{Path, PathBuf};

use hikari_document::{DocumentId, DocumentStore, DraftChange, LoadError, load_ass_file_sync};
use hikari_i18n::{FluentArgs, I18n};
use hikari_settings::{
    Defaults, FileStore, SettingValue, SettingsStorage, WindowId, find_setting, ids,
    load_project_file, project_may_set,
};
use hikari_shell::WindowRequest;
use serde::{Deserialize, Serialize};

use crate::windows::ShellWindowId;

pub const PROJECT_FOLDER_NAME: &str = ".hikari";
pub const MAX_PROJECT_ROOT_DEPTH: usize = 32;
const MAX_SKILL_BYTES: usize = 256 * 1024;
const MAX_PROJECT_FILE_BYTES: u64 = 4 * 1024 * 1024;

fn read_bounded_bytes(path: &Path, limit: u64) -> Option<Vec<u8>> {
    let file = fs::File::open(path).ok()?;
    let mut buf = Vec::new();
    file.take(limit.saturating_add(1))
        .read_to_end(&mut buf)
        .ok()?;
    (buf.len() as u64 <= limit).then_some(buf)
}

fn read_bounded_string(path: &Path, limit: u64) -> Option<String> {
    let bytes = read_bounded_bytes(path, limit)?;
    String::from_utf8(bytes).ok()
}

const BUILTIN_KARAOKE_SKILL: &str =
    include_str!("../../ai-sidecar/skills/karaoke-templater/SKILL.md");
const BUILTIN_TRANSLATION_SKILL: &str =
    include_str!("../../ai-sidecar/skills/translation/SKILL.md");
const BUILTIN_TYPESETTING_SKILL: &str =
    include_str!("../../ai-sidecar/skills/typesetting/SKILL.md");

/// Canonicalizes an existing directory path, failing closed if it does not exist or is not a directory.
pub fn canonical_existing_dir(path: &Path) -> Option<PathBuf> {
    let canonical = fs::canonicalize(path).ok()?;
    canonical.is_dir().then_some(canonical)
}

/// Canonicalizes an existing filesystem path, failing closed on any I/O error.
pub fn canonical_existing_path(path: &Path) -> Option<PathBuf> {
    fs::canonicalize(path).ok()
}

/// Finds the nearest enclosing directory containing `.hikari/`, bounded by [`MAX_PROJECT_ROOT_DEPTH`]
/// and failing closed on canonicalization.
pub fn nearest_project_root(path: &Path) -> Option<PathBuf> {
    let canonical = canonical_existing_path(path)?;
    let start = if canonical.is_dir() {
        canonical.as_path()
    } else {
        canonical.parent()?
    };
    for ancestor in start.ancestors().take(MAX_PROJECT_ROOT_DEPTH) {
        let marker = ancestor.join(PROJECT_FOLDER_NAME);
        if marker.is_dir() {
            return canonical_existing_dir(ancestor);
        }
    }
    None
}

/// Returns whether `project_root` is covered by any canonical entry in `trusted_folders`, failing closed.
pub fn is_folder_trusted(project_root: &Path, trusted_folders: &[String]) -> bool {
    let Some(canonical_root) = canonical_existing_dir(project_root) else {
        return false;
    };
    trusted_folders.iter().any(|entry| {
        let Some(canonical_trusted) = canonical_existing_dir(Path::new(entry)) else {
            return false;
        };
        canonical_root == canonical_trusted || canonical_root.starts_with(&canonical_trusted)
    })
}

pub fn project_display_name(root: &Path) -> String {
    root.file_name()
        .and_then(|n| n.to_str())
        .unwrap_or_default()
        .to_owned()
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct BuiltinSkill {
    pub name: String,
    pub description: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkillProblem {
    None,
    InvalidName,
    MissingSkillFile,
    TooLargeOrNotUtf8,
    MissingFrontmatter,
    NameMismatch,
    MissingDescription,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillCheck {
    pub name: String,
    pub description: String,
    pub problem: SkillProblem,
    pub problem_text: String,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SkillRowStatus {
    Offered,
    Hidden,
    Broken,
}

impl SkillRowStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Offered => "offered",
            Self::Hidden => "hidden",
            Self::Broken => "broken",
        }
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillRow {
    pub name: String,
    pub description: String,
    pub status: SkillRowStatus,
    pub problem: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SkillGroup {
    pub group: String,
    pub folder: String,
    pub rows: Vec<SkillRow>,
}

pub fn check_skill(folder_name: &str, bytes: &[u8], i18n: &I18n) -> SkillCheck {
    if !is_valid_skill_name(folder_name) {
        return SkillCheck {
            name: folder_name.to_owned(),
            description: String::new(),
            problem: SkillProblem::InvalidName,
            problem_text: i18n.get("skills-the-folder-s-name-isn").into_owned(),
        };
    }
    if bytes.len() > MAX_SKILL_BYTES {
        return SkillCheck {
            name: folder_name.to_owned(),
            description: String::new(),
            problem: SkillProblem::TooLargeOrNotUtf8,
            problem_text: i18n.get("skills-skill-md-isn-t-utf").into_owned(),
        };
    }
    let Ok(text) = std::str::from_utf8(bytes) else {
        return SkillCheck {
            name: folder_name.to_owned(),
            description: String::new(),
            problem: SkillProblem::TooLargeOrNotUtf8,
            problem_text: i18n.get("skills-skill-md-isn-t-utf").into_owned(),
        };
    };
    let Some(rest) = text
        .strip_prefix("---\n")
        .or_else(|| text.strip_prefix("---\r\n"))
    else {
        return SkillCheck {
            name: folder_name.to_owned(),
            description: String::new(),
            problem: SkillProblem::MissingFrontmatter,
            problem_text: i18n.get("skills-skill-md-doesn-t-start").into_owned(),
        };
    };
    let mut declared_name = None;
    let mut description = None;
    let mut closed = false;
    for line in rest.lines() {
        let trimmed = line.trim();
        if trimmed == "---" {
            closed = true;
            break;
        }
        if let Some((key, val)) = trimmed.split_once(':') {
            let k = key.trim();
            let v = val.trim().trim_matches('"').trim_matches('\'');
            if k == "name" {
                declared_name = Some(v.to_owned());
            } else if k == "description" {
                description = Some(v.to_owned());
            }
        }
    }
    if !closed {
        return SkillCheck {
            name: folder_name.to_owned(),
            description: String::new(),
            problem: SkillProblem::MissingFrontmatter,
            problem_text: i18n.get("skills-skill-md-doesn-t-start").into_owned(),
        };
    }
    if let Some(ref decl) = declared_name
        && decl != folder_name
    {
        let mut args = FluentArgs::new();
        args.set("arg1", decl.as_str());
        args.set("arg2", folder_name);
        return SkillCheck {
            name: folder_name.to_owned(),
            description: String::new(),
            problem: SkillProblem::NameMismatch,
            problem_text: i18n.format("skills-skill-md-says-name-but", &args),
        };
    }
    let Some(desc) = description.filter(|d| !d.is_empty()) else {
        return SkillCheck {
            name: folder_name.to_owned(),
            description: String::new(),
            problem: SkillProblem::MissingDescription,
            problem_text: i18n.get("skills-skill-md-has-no-description").into_owned(),
        };
    };
    SkillCheck {
        name: folder_name.to_owned(),
        description: desc,
        problem: SkillProblem::None,
        problem_text: String::new(),
    }
}

pub fn builtin_skills(i18n: &I18n) -> Vec<BuiltinSkill> {
    let sources = [
        ("karaoke-templater", BUILTIN_KARAOKE_SKILL),
        ("translation", BUILTIN_TRANSLATION_SKILL),
        ("typesetting", BUILTIN_TYPESETTING_SKILL),
    ];
    sources
        .into_iter()
        .map(|(name, raw)| {
            let checked = check_skill(name, raw.as_bytes(), i18n);
            BuiltinSkill {
                name: checked.name,
                description: checked.description,
            }
        })
        .collect()
}

fn is_valid_skill_name(name: &str) -> bool {
    if name.is_empty() || name.starts_with('-') || name.ends_with('-') || name.contains("--") {
        return false;
    }
    name.bytes()
        .all(|b| b.is_ascii_lowercase() || b.is_ascii_digit() || b == b'-')
}

fn scan_skills_folder(dir: &Path, i18n: &I18n) -> Vec<SkillCheck> {
    let Ok(entries) = fs::read_dir(dir) else {
        return Vec::new();
    };
    let mut names: Vec<(String, PathBuf)> = entries
        .flatten()
        .filter_map(|e| {
            let p = e.path();
            let meta = fs::symlink_metadata(&p).ok()?;
            if !meta.is_dir() || meta.file_type().is_symlink() {
                return None;
            }
            e.file_name().to_str().map(|s| (s.to_owned(), p))
        })
        .collect();
    names.sort_by(|a, b| a.0.cmp(&b.0));
    names
        .into_iter()
        .map(|(name, path)| {
            let skill_md = path.join("SKILL.md");
            let valid_file = fs::symlink_metadata(&skill_md)
                .ok()
                .is_some_and(|m| m.is_file() && !m.file_type().is_symlink());
            if !valid_file {
                return SkillCheck {
                    name,
                    description: String::new(),
                    problem: SkillProblem::MissingSkillFile,
                    problem_text: i18n.get("skills-the-folder-has-no-skill").into_owned(),
                };
            }
            let Ok(file) = fs::File::open(&skill_md) else {
                return SkillCheck {
                    name,
                    description: String::new(),
                    problem: SkillProblem::MissingSkillFile,
                    problem_text: i18n.get("skills-the-folder-has-no-skill").into_owned(),
                };
            };
            let mut bytes = Vec::new();
            if file
                .take((MAX_SKILL_BYTES as u64).saturating_add(1))
                .read_to_end(&mut bytes)
                .is_err()
            {
                return SkillCheck {
                    name,
                    description: String::new(),
                    problem: SkillProblem::MissingSkillFile,
                    problem_text: i18n.get("skills-the-folder-has-no-skill").into_owned(),
                };
            }
            check_skill(&name, &bytes, i18n)
        })
        .collect()
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectSessionWindow {
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub project: Option<String>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectSessionTab {
    pub subtitles: String,
    #[serde(default, skip_serializing_if = "Option::is_none")]
    pub window: Option<usize>,
}

#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
pub struct ProjectSessionFile {
    pub version: u32,
    pub program: String,
    #[serde(default)]
    pub closed: bool,
    #[serde(default)]
    pub windows: Vec<ProjectSessionWindow>,
    #[serde(default)]
    pub tabs: Vec<ProjectSessionTab>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SessionParseFailure {
    pub message: String,
}

pub fn write_project_session_json(session: &ProjectSessionFile) -> Vec<u8> {
    serde_json::to_vec_pretty(session).unwrap_or_default()
}

pub fn read_project_session_json(
    bytes: &[u8],
    i18n: &I18n,
) -> Result<ProjectSessionFile, SessionParseFailure> {
    let val: serde_json::Value = serde_json::from_slice(bytes).map_err(|err| {
        let mut args = FluentArgs::new();
        args.set("arg1", err.to_string());
        SessionParseFailure {
            message: i18n.format("session-it-is-not-valid-json", &args),
        }
    })?;
    let Some(obj) = val.as_object() else {
        return Err(SessionParseFailure {
            message: i18n.get("session-it-is-not-a-session").into_owned(),
        });
    };
    let mut windows = Vec::new();
    if let Some(raw_windows) = obj.get("windows") {
        let Some(arr) = raw_windows.as_array() else {
            return Err(SessionParseFailure {
                message: i18n.get("session-windows-is-not-a-list").into_owned(),
            });
        };
        for (idx, item) in arr.iter().enumerate() {
            let Some(win_obj) = item.as_object() else {
                let mut args = FluentArgs::new();
                args.set("arg1", (idx + 1) as i64);
                return Err(SessionParseFailure {
                    message: i18n.format("session-window-is-not-an-object", &args),
                });
            };
            let project = if let Some(proj_val) = win_obj.get("project") {
                let Some(proj_str) = proj_val.as_str() else {
                    let mut args = FluentArgs::new();
                    args.set("arg1", (idx + 1) as i64);
                    args.set("arg2", "project");
                    return Err(SessionParseFailure {
                        message: i18n.format("session-window-has-the-wrong-type", &args),
                    });
                };
                Some(proj_str.to_owned())
            } else {
                None
            };
            windows.push(ProjectSessionWindow { project });
        }
    }
    let mut tabs = Vec::new();
    if let Some(raw_tabs) = obj.get("tabs") {
        let Some(arr) = raw_tabs.as_array() else {
            return Err(SessionParseFailure {
                message: i18n.get("session-tabs-is-not-a-list").into_owned(),
            });
        };
        for item in arr {
            if let Ok(tab) = serde_json::from_value::<ProjectSessionTab>(item.clone()) {
                tabs.push(tab);
            }
        }
    }
    Ok(ProjectSessionFile {
        version: obj.get("version").and_then(|v| v.as_u64()).unwrap_or(1) as u32,
        program: obj
            .get("program")
            .and_then(|v| v.as_str())
            .unwrap_or("HikariSub")
            .to_owned(),
        closed: obj.get("closed").and_then(|v| v.as_bool()).unwrap_or(true),
        windows,
        tabs,
    })
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectOfferBarState {
    pub visible: bool,
    pub folder: PathBuf,
    pub name: String,
    pub text: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectOpenOutcome {
    pub ok: bool,
    pub window: ShellWindowId,
    pub brought_to_front: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RecentProjectEntry {
    pub path: PathBuf,
    pub missing: bool,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ProjectLastTabs {
    pub count: usize,
    pub names: Vec<String>,
    pub paths: Vec<PathBuf>,
    pub reopen_button_text: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ExportStepConfig {
    pub id: String,
    pub on: bool,
    pub input_fps: f64,
    pub output_fps: f64,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportStepResult {
    pub id: String,
    pub state: String,
    pub problem: String,
}

#[derive(Debug, Clone, PartialEq)]
pub struct ExportSetup {
    pub name: String,
    pub format: String,
    pub fps: Option<f64>,
    pub merge_overlaps: bool,
    pub extension: String,
    pub from_file_steps: Vec<String>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ExportResult {
    pub ok: bool,
    pub steps_failed: bool,
    pub steps: Vec<ExportStepResult>,
}

pub fn normalize_legacy_export_format(raw: &str) -> &'static str {
    match raw {
        "txt" | "text" => "text",
        "mdvd" | "microdvd" => "microdvd",
        "tmp" | "tmplayer" => "tmplayer",
        "vtt" => "vtt",
        "srt" => "srt",
        "ttml" => "ttml",
        "sbv" => "sbv",
        "mpl2" => "mpl2",
        _ => "srt",
    }
}

pub fn extension_for_export_format(format: &str) -> &'static str {
    match normalize_legacy_export_format(format) {
        "text" => "txt",
        "microdvd" => "sub",
        "tmplayer" => "txt",
        "vtt" => "vtt",
        "ttml" => "ttml",
        "sbv" => "sbv",
        "mpl2" => "txt",
        _ => "srt",
    }
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct MisspellingMark {
    pub start: usize,
    pub end: usize,
    pub word: String,
    pub suggestions: Vec<String>,
}

#[derive(Debug, Clone)]
pub struct ProjectWindowState {
    pub id: ShellWindowId,
    pub project_root: Option<PathBuf>,
    pub tabs: Vec<DocumentId>,
    pub current_tab: Option<usize>,
    pub visible: bool,
    pub offer_bar: Option<ProjectOfferBarState>,
    pub toasts: Vec<String>,
    pub pending_close_project: Vec<DocumentId>,
}

impl ProjectWindowState {
    fn new(id: ShellWindowId) -> Self {
        Self {
            id,
            project_root: None,
            tabs: Vec::new(),
            current_tab: None,
            visible: true,
            offer_bar: None,
            toasts: Vec::new(),
            pending_close_project: Vec::new(),
        }
    }

    pub fn active_document(&self) -> Option<DocumentId> {
        self.current_tab.and_then(|idx| self.tabs.get(idx).copied())
    }

    pub fn home(&self) -> bool {
        self.tabs.is_empty()
    }

    pub fn project_name(&self) -> String {
        self.project_root
            .as_deref()
            .map(project_display_name)
            .unwrap_or_default()
    }

    pub fn close_project_enabled(&self) -> bool {
        self.project_root.is_some()
    }
}

/// Multi-window project coordinator integrating bounded `.hikari` root discovery, fail-closed
/// trust matching, per-window `hikari-settings` project tiers, skills, spelling, export, and Discord presence.
pub struct ProjectWindowsCoordinator {
    user_folder: PathBuf,
    dictionary_dir: PathBuf,
    settings: FileStore,
    store: DocumentStore,
    windows: BTreeMap<ShellWindowId, ProjectWindowState>,
    next_window_id: usize,
    active_window: ShellWindowId,
    recent_projects: Vec<PathBuf>,
    project_last_tabs: HashMap<PathBuf, Vec<PathBuf>>,
    project_overrides: HashMap<ShellWindowId, HashSet<String>>,
    user_added_words: HashSet<String>,
    dictionaries: HashMap<String, HashSet<String>>,
    file_export_steps: HashMap<DocumentId, Vec<String>>,
    projects_changed_count: usize,
    tab_joined_events: Vec<(ShellWindowId, String)>,
    project_offered_events: Vec<(ShellWindowId, PathBuf, String)>,
    opened_external_urls: Vec<PathBuf>,
    presence_enabled: bool,
    discord_activity: String,
    i18n: I18n,
}

impl ProjectWindowsCoordinator {
    pub fn new(
        user_folder: impl Into<PathBuf>,
        dictionary_dir: impl Into<PathBuf>,
        i18n: I18n,
    ) -> Self {
        let user_folder = user_folder.into();
        let dictionary_dir = dictionary_dir.into();
        let settings_dir = user_folder.join("settings");
        let _ = fs::create_dir_all(&settings_dir);
        let mut settings = FileStore::open(settings_dir, Defaults::default());
        settings.open_window(WindowId(0), None, false);

        let mut windows = BTreeMap::new();
        windows.insert(ShellWindowId(0), ProjectWindowState::new(ShellWindowId(0)));
        let mut coord = Self {
            user_folder,
            dictionary_dir,
            settings,
            store: DocumentStore::new(),
            windows,
            next_window_id: 1,
            active_window: ShellWindowId(0),
            recent_projects: Vec::new(),
            project_last_tabs: HashMap::new(),
            project_overrides: HashMap::new(),
            user_added_words: HashSet::new(),
            dictionaries: HashMap::new(),
            file_export_steps: HashMap::new(),
            projects_changed_count: 0,
            tab_joined_events: Vec::new(),
            project_offered_events: Vec::new(),
            opened_external_urls: Vec::new(),
            presence_enabled: false,
            discord_activity: String::new(),
            i18n,
        };
        coord.reload_dictionaries();
        coord
    }

    pub fn user_folder(&self) -> &Path {
        &self.user_folder
    }

    pub fn settings(&self) -> &FileStore {
        &self.settings
    }

    pub fn settings_mut(&mut self) -> &mut FileStore {
        &mut self.settings
    }

    pub fn set_setting(&mut self, id: &str, value: impl Into<SettingValue>) -> bool {
        let ok = self.settings.set(id, value).is_ok();
        if ok {
            self.refresh_discord_presence();
        }
        ok
    }

    pub fn reset_setting(&mut self, id: &str) {
        self.settings.reset(id);
        self.refresh_discord_presence();
    }

    pub fn store(&self) -> &DocumentStore {
        &self.store
    }

    pub fn store_mut(&mut self) -> &mut DocumentStore {
        &mut self.store
    }

    pub fn active_window(&self) -> ShellWindowId {
        self.active_window
    }

    pub fn activate_window(&mut self, window: ShellWindowId) -> bool {
        if !self.windows.get(&window).is_some_and(|w| w.visible) {
            return false;
        }
        self.active_window = window;
        self.refresh_discord_presence();
        true
    }

    pub fn window(&self, window: ShellWindowId) -> Option<&ProjectWindowState> {
        self.windows.get(&window)
    }

    pub fn project_root(&self, window: ShellWindowId) -> Option<&Path> {
        self.windows
            .get(&window)
            .and_then(|w| w.project_root.as_deref())
    }

    pub fn projects_changed_count(&self) -> usize {
        self.projects_changed_count
    }

    pub fn tab_joined_events(&self) -> &[(ShellWindowId, String)] {
        &self.tab_joined_events
    }

    pub fn project_offered_events(&self) -> &[(ShellWindowId, PathBuf, String)] {
        &self.project_offered_events
    }

    pub fn opened_external_urls(&self) -> &[PathBuf] {
        &self.opened_external_urls
    }

    pub fn set_presence_enabled(&mut self, enabled: bool) {
        self.presence_enabled = enabled;
        self.refresh_discord_presence();
    }

    pub fn discord_activity(&self) -> &str {
        &self.discord_activity
    }

    pub fn window_title(&self, window: ShellWindowId) -> String {
        let Some(win) = self.windows.get(&window) else {
            return "HikariSub".to_owned();
        };
        let doc_title = win.active_document().map(|doc| {
            self.store
                .destination(doc)
                .and_then(|p| p.file_name())
                .and_then(|n| n.to_str())
                .map_or_else(
                    || self.i18n.get("documents-untitled").into_owned(),
                    str::to_owned,
                )
        });
        let project = win.project_name();
        match (doc_title, project.is_empty()) {
            (Some(doc), false) => format!("{doc} - {project} - HikariSub"),
            (Some(doc), true) => format!("{doc} - HikariSub"),
            (None, false) => format!("{project} - HikariSub"),
            (None, true) => "HikariSub".to_owned(),
        }
    }

    pub fn window_tab_titles(&self, window: ShellWindowId) -> Vec<String> {
        let Some(win) = self.windows.get(&window) else {
            return Vec::new();
        };
        win.tabs
            .iter()
            .map(|&doc| {
                self.store
                    .destination(doc)
                    .and_then(|p| p.file_name())
                    .and_then(|n| n.to_str())
                    .map_or_else(
                        || self.i18n.get("documents-untitled").into_owned(),
                        str::to_owned,
                    )
            })
            .collect()
    }

    pub fn recent_projects(&self) -> Vec<RecentProjectEntry> {
        self.recent_projects
            .iter()
            .map(|path| RecentProjectEntry {
                path: path.clone(),
                missing: !path.is_dir(),
            })
            .collect()
    }

    pub fn open_folder(&mut self, folder: &Path, from_window: ShellWindowId) -> ProjectOpenOutcome {
        let Some(canonical) = canonical_existing_dir(folder) else {
            return ProjectOpenOutcome {
                ok: false,
                window: from_window,
                brought_to_front: false,
            };
        };

        if let Some((&existing_id, _)) = self
            .windows
            .iter()
            .find(|(_, w)| w.visible && w.project_root.as_deref() == Some(canonical.as_path()))
        {
            self.activate_window(existing_id);
            return ProjectOpenOutcome {
                ok: true,
                window: existing_id,
                brought_to_front: true,
            };
        }

        let target_window = if self
            .windows
            .get(&from_window)
            .is_some_and(|w| w.visible && w.tabs.is_empty() && w.project_root.is_none())
        {
            from_window
        } else {
            self.create_window()
        };

        self.bind_project_to_window(target_window, canonical.clone());
        self.record_recent_project(canonical);
        self.activate_window(target_window);
        ProjectOpenOutcome {
            ok: true,
            window: target_window,
            brought_to_front: false,
        }
    }

    pub fn open_file(&mut self, path: impl AsRef<Path>) -> Result<DocumentId, LoadError> {
        self.open_file_in(self.active_window, path)
    }

    pub fn open_file_in(
        &mut self,
        window: ShellWindowId,
        path: impl AsRef<Path>,
    ) -> Result<DocumentId, LoadError> {
        let path = path.as_ref();
        let staged = load_ass_file_sync(path, None)?;
        let doc = self.store.activate(staged)?;
        if let Some(win) = self.windows.get_mut(&window) {
            win.tabs.push(doc);
            win.current_tab = Some(win.tabs.len() - 1);
        }
        self.maybe_offer_or_bind_project(window, path);
        self.refresh_discord_presence();
        Ok(doc)
    }

    pub fn select_tab(&mut self, window: ShellWindowId, index: usize) -> bool {
        let Some(win) = self.windows.get_mut(&window) else {
            return false;
        };
        if index >= win.tabs.len() {
            return false;
        }
        win.current_tab = Some(index);
        self.refresh_discord_presence();
        true
    }

    pub fn accept_project_offer(&mut self, window: ShellWindowId) -> bool {
        let Some(offer) = self
            .windows
            .get_mut(&window)
            .and_then(|w| w.offer_bar.take())
        else {
            return false;
        };
        self.bind_project_to_window(window, offer.folder.clone());
        self.record_recent_project(offer.folder);
        true
    }

    pub fn move_tab(&mut self, doc: DocumentId, target_window: ShellWindowId) -> bool {
        let Some(source_window) = self
            .windows
            .iter()
            .find_map(|(&wid, w)| w.tabs.contains(&doc).then_some(wid))
        else {
            return false;
        };
        if !self.windows.get(&target_window).is_some_and(|w| w.visible) {
            return false;
        }
        let target_project = self
            .windows
            .get(&target_window)
            .and_then(|w| w.project_root.clone());
        if let Some(src) = self.windows.get_mut(&source_window) {
            src.tabs.retain(|&id| id != doc);
            src.current_tab = if src.tabs.is_empty() {
                None
            } else {
                Some(src.current_tab.unwrap_or(0).min(src.tabs.len() - 1))
            };
        }
        if let Some(dst) = self.windows.get_mut(&target_window) {
            dst.tabs.push(doc);
            dst.current_tab = Some(dst.tabs.len() - 1);
            if let Some(ref root) = target_project {
                let name = project_display_name(root);
                let mut args = FluentArgs::new();
                args.set("arg1", name.as_str());
                let toast = self.i18n.format("project-this-tab-now-uses-the", &args);
                dst.toasts.push(toast);
                self.tab_joined_events.push((target_window, name));
            }
        }
        true
    }

    pub fn move_tab_to_new_window(&mut self, doc: DocumentId) -> Option<ShellWindowId> {
        let new_id = self.create_window();
        if self.move_tab(doc, new_id) {
            self.activate_window(new_id);
            Some(new_id)
        } else {
            self.windows.remove(&new_id);
            None
        }
    }

    pub fn audio_play_mono(&self, window: ShellWindowId) -> bool {
        self.settings
            .boolean(ids::AUDIO_PLAY_MONO, settings_window_id(window))
    }

    pub fn video_subtitles_at_screen_size(&self, window: ShellWindowId) -> bool {
        self.settings
            .integer(ids::VIDEO_PREVIEW_SUBTITLES_AT, settings_window_id(window))
            == 1
    }

    pub fn apply_project_settings(
        &mut self,
        window: ShellWindowId,
        set_values: &[(&str, SettingValue)],
        unset_keys: &[&str],
    ) -> bool {
        let Some(root) = self.project_root(window).map(Path::to_path_buf) else {
            return false;
        };
        let toml_path = root.join(PROJECT_FOLDER_NAME).join("project.toml");
        let trusted =
            is_folder_trusted(&root, &self.settings.list(ids::TRUST_FOLDERS, WindowId(0)));
        let mut storage = load_project_file(&toml_path).unwrap_or_default();
        for &(key, ref val) in set_values {
            if let Some(def) = find_setting(key)
                && project_may_set(def, trusted)
            {
                storage.write(def, val.clone());
            }
        }
        for &key in unset_keys {
            if let Some(def) = find_setting(key) {
                storage.remove(def);
            }
        }
        self.settings
            .set_project(settings_window_id(window), Some(storage));
        self.refresh_discord_presence();
        true
    }

    pub fn review_close_project(&mut self, window: ShellWindowId) -> Vec<DocumentId> {
        let dirty: Vec<DocumentId> = self
            .windows
            .get(&window)
            .map(|w| {
                w.tabs
                    .iter()
                    .copied()
                    .filter(|&doc| self.store.session(doc).is_some_and(|s| s.is_dirty()))
                    .collect()
            })
            .unwrap_or_default();
        if let Some(win) = self.windows.get_mut(&window) {
            win.pending_close_project = dirty.clone();
        }
        dirty
    }

    pub fn cancel_close_project(&mut self, window: ShellWindowId) {
        if let Some(win) = self.windows.get_mut(&window) {
            win.pending_close_project.clear();
        }
    }

    pub fn finish_close_project(&mut self, window: ShellWindowId) -> bool {
        let Some(win) = self.windows.get_mut(&window) else {
            return false;
        };
        let root = win.project_root.take();
        let tab_paths: Vec<PathBuf> = win
            .tabs
            .iter()
            .filter_map(|&doc| self.store.destination(doc).map(Path::to_path_buf))
            .collect();
        if let Some(root_path) = root
            && !tab_paths.is_empty()
        {
            self.project_last_tabs.insert(root_path, tab_paths);
        }
        win.tabs.clear();
        win.current_tab = None;
        win.pending_close_project.clear();
        win.offer_bar = None;
        self.settings.set_project(settings_window_id(window), None);
        self.project_overrides.remove(&window);
        self.refresh_discord_presence();
        true
    }

    pub fn project_last_tabs(&self, window: ShellWindowId) -> ProjectLastTabs {
        let paths = self
            .project_root(window)
            .and_then(|root| self.project_last_tabs.get(root))
            .cloned()
            .unwrap_or_default();
        let names: Vec<String> = paths
            .iter()
            .filter_map(|p| p.file_name().and_then(|n| n.to_str()).map(str::to_owned))
            .collect();
        let count = names.len();
        let mut args = FluentArgs::new();
        args.set("arg1", count as i64);
        let reopen_button_text = self.i18n.format("home-reopen-last-tabs", &args);
        ProjectLastTabs {
            count,
            names,
            paths,
            reopen_button_text,
        }
    }

    pub fn reopen_project_last_tabs(&mut self, window: ShellWindowId) -> usize {
        let last = self.project_last_tabs(window);
        let mut opened = 0;
        for path in last.paths {
            if self.open_file_in(window, &path).is_ok() {
                opened += 1;
            }
        }
        opened
    }

    pub fn forward_launch(&mut self, paths: &[PathBuf], request: WindowRequest) -> ShellWindowId {
        let mut dirs = Vec::new();
        let mut files = Vec::new();
        for p in paths {
            if p.is_dir() {
                dirs.push(p.clone());
            } else {
                files.push(p.clone());
            }
        }
        let target = if let Some(dir) = dirs.first() {
            let outcome = self.open_folder(dir, self.active_window);
            outcome.window
        } else if request == WindowRequest::New {
            let new_win = self.create_window();
            self.activate_window(new_win);
            new_win
        } else {
            self.active_window
        };
        for file in files {
            let _ = self.open_file_in(target, &file);
        }
        target
    }

    pub fn save_project_session(&self, path: &Path) -> Option<ProjectSessionFile> {
        let visible_windows: Vec<&ProjectWindowState> =
            self.windows.values().filter(|w| w.visible).collect();
        let multi = visible_windows.len() > 1;
        let mut windows = Vec::with_capacity(visible_windows.len());
        let mut tabs = Vec::new();
        for (slot, win) in visible_windows.iter().enumerate() {
            windows.push(ProjectSessionWindow {
                project: win
                    .project_root
                    .as_ref()
                    .map(|p| p.to_string_lossy().into_owned()),
            });
            for &doc in &win.tabs {
                if let Some(p) = self.store.destination(doc) {
                    tabs.push(ProjectSessionTab {
                        subtitles: p.to_string_lossy().into_owned(),
                        window: if multi { Some(slot) } else { None },
                    });
                }
            }
        }
        let session = ProjectSessionFile {
            version: 1,
            program: "HikariSub".to_owned(),
            closed: true,
            windows,
            tabs,
        };
        if let Some(parent) = path.parent() {
            let _ = fs::create_dir_all(parent);
        }
        fs::write(path, write_project_session_json(&session)).ok()?;
        Some(session)
    }

    pub fn load_project_session(&mut self, path: &Path) -> Result<(), SessionParseFailure> {
        let bytes = read_bounded_bytes(path, MAX_PROJECT_FILE_BYTES).ok_or_else(|| {
            SessionParseFailure {
                message: self.i18n.get("session-it-could-not-be-read").into_owned(),
            }
        })?;
        let session = read_project_session_json(&bytes, &self.i18n)?;
        let non_primary: Vec<ShellWindowId> = self
            .windows
            .keys()
            .copied()
            .filter(|&id| id != ShellWindowId(0))
            .collect();
        for id in non_primary {
            self.windows.remove(&id);
            self.settings.close_window(settings_window_id(id));
        }
        if let Some(w0) = self.windows.get_mut(&ShellWindowId(0)) {
            w0.tabs.clear();
            w0.current_tab = None;
            w0.project_root = None;
            w0.offer_bar = None;
            w0.visible = true;
        }
        self.settings.set_project(WindowId(0), None);
        let mut slots = Vec::new();
        for (idx, w) in session.windows.iter().enumerate() {
            let wid = if idx == 0 {
                ShellWindowId(0)
            } else {
                self.create_window()
            };
            if let Some(ref proj) = w.project
                && let Some(canonical) = canonical_existing_dir(Path::new(proj))
            {
                self.bind_project_to_window(wid, canonical);
            }
            slots.push(wid);
        }
        if slots.is_empty() {
            slots.push(ShellWindowId(0));
        }
        for tab in &session.tabs {
            let wid = slots
                .get(tab.window.unwrap_or(0))
                .copied()
                .unwrap_or(ShellWindowId(0));
            let _ = self.open_file_in(wid, Path::new(&tab.subtitles));
        }
        Ok(())
    }

    pub fn skills_groups(&self, window: ShellWindowId) -> Vec<SkillGroup> {
        let mut groups = Vec::new();
        let mut claimed_by_project = HashSet::new();
        let mut claimed_by_mine = HashSet::new();

        if let Some(root) = self.project_root(window) {
            let folder = root.join(PROJECT_FOLDER_NAME).join("skills");
            let display = PathBuf::from(project_display_name(root))
                .join(PROJECT_FOLDER_NAME)
                .join("skills")
                .to_string_lossy()
                .into_owned();
            let mut rows = Vec::new();
            for checked in scan_skills_folder(&folder, &self.i18n) {
                let status = if checked.problem == SkillProblem::None {
                    claimed_by_project.insert(checked.name.clone());
                    SkillRowStatus::Offered
                } else {
                    SkillRowStatus::Broken
                };
                rows.push(SkillRow {
                    name: checked.name,
                    description: checked.description,
                    status,
                    problem: checked.problem_text,
                });
            }
            groups.push(SkillGroup {
                group: "project".to_owned(),
                folder: display,
                rows,
            });
        }

        let mine_dir = self.user_folder.join("ai").join("skills");
        let mut mine_rows = Vec::new();
        for checked in scan_skills_folder(&mine_dir, &self.i18n) {
            let status = if checked.problem != SkillProblem::None {
                SkillRowStatus::Broken
            } else if claimed_by_project.contains(&checked.name) {
                SkillRowStatus::Hidden
            } else {
                claimed_by_mine.insert(checked.name.clone());
                SkillRowStatus::Offered
            };
            mine_rows.push(SkillRow {
                name: checked.name,
                description: checked.description,
                status,
                problem: checked.problem_text,
            });
        }
        groups.push(SkillGroup {
            group: "mine".to_owned(),
            folder: mine_dir.to_string_lossy().into_owned(),
            rows: mine_rows,
        });

        let mut builtin_rows = Vec::new();
        for skill in builtin_skills(&self.i18n) {
            let status = if claimed_by_project.contains(&skill.name)
                || claimed_by_mine.contains(&skill.name)
            {
                SkillRowStatus::Hidden
            } else {
                SkillRowStatus::Offered
            };
            builtin_rows.push(SkillRow {
                name: skill.name,
                description: skill.description,
                status,
                problem: String::new(),
            });
        }
        groups.push(SkillGroup {
            group: "builtin".to_owned(),
            folder: String::new(),
            rows: builtin_rows,
        });
        groups
    }

    pub fn open_project_skills_folder(&mut self, window: ShellWindowId) -> bool {
        let Some(root) = self.project_root(window).map(Path::to_path_buf) else {
            return false;
        };
        let skills_dir = root.join(PROJECT_FOLDER_NAME).join("skills");
        if fs::create_dir_all(&skills_dir).is_err() {
            return false;
        }
        self.opened_external_urls.push(skills_dir);
        true
    }

    pub fn reload_dictionaries(&mut self) {
        self.dictionaries.clear();
        let Ok(entries) = fs::read_dir(&self.dictionary_dir) else {
            return;
        };
        for entry in entries.flatten() {
            let path = entry.path();
            if path.extension().and_then(|e| e.to_str()) != Some("dic") {
                continue;
            }
            let Some(lang) = path.file_stem().and_then(|s| s.to_str()) else {
                continue;
            };
            if let Some(text) = read_bounded_string(&path, MAX_PROJECT_FILE_BYTES) {
                let words: HashSet<String> = text
                    .lines()
                    .skip(1)
                    .map(|l| l.trim().to_owned())
                    .filter(|l| !l.is_empty())
                    .collect();
                self.dictionaries.insert(lang.to_owned(), words);
            }
        }
    }

    pub fn dictionary_language(&self, window: ShellWindowId) -> String {
        self.settings
            .text(ids::EDITOR_DICTIONARY_LANGUAGE, settings_window_id(window))
    }

    pub fn spellchecker_enabled(&self, window: ShellWindowId) -> bool {
        self.settings
            .boolean(ids::EDITOR_SPELLCHECKER, settings_window_id(window))
    }

    pub fn misspellings_in(&self, window: ShellWindowId) -> Vec<MisspellingMark> {
        let Some(doc) = self
            .windows
            .get(&window)
            .and_then(ProjectWindowState::active_document)
        else {
            return Vec::new();
        };
        let Some(session) = self.store.session(doc) else {
            return Vec::new();
        };
        let Some(line) = session.document().lines().next() else {
            return Vec::new();
        };
        let text = String::from_utf8_lossy(&line.text);
        let lang = self.dictionary_language(window);
        let dict = self.dictionaries.get(&lang);
        let project_words = self.project_dictionary_words(window);

        let mut marks = Vec::new();
        let mut idx = 0;
        for part in text.split(' ') {
            let start = idx;
            let end = start + part.len();
            idx = end + 1;
            let trimmed = part.trim_matches(|c: char| !c.is_alphabetic());
            if trimmed.is_empty() {
                continue;
            }
            let in_dict = dict.is_some_and(|words| words.contains(trimmed));
            let in_user = self.user_added_words.contains(trimmed);
            let in_project = project_words.contains(trimmed);
            if !in_dict && !in_user && !in_project {
                let suggestions = dict
                    .map(|words| {
                        let mut cands: Vec<String> = words
                            .iter()
                            .filter(|w| {
                                w.chars().next() == trimmed.chars().next()
                                    && (w.len() as isize - trimmed.len() as isize).abs() <= 2
                            })
                            .cloned()
                            .collect();
                        cands.sort();
                        cands
                    })
                    .unwrap_or_default();
                marks.push(MisspellingMark {
                    start,
                    end: start + trimmed.len(),
                    word: trimmed.to_owned(),
                    suggestions,
                });
            }
        }
        marks
    }

    pub fn add_editor_word(&mut self, window: ShellWindowId, word: &str, to_project: bool) -> bool {
        if word.is_empty() || word.contains(['\r', '\n']) {
            return false;
        }
        if to_project && let Some(root) = self.project_root(window).map(Path::to_path_buf) {
            let path = root.join(PROJECT_FOLDER_NAME).join("dictionary.txt");
            if let Some(parent) = path.parent() {
                let _ = fs::create_dir_all(parent);
            }
            let mut existing =
                read_bounded_string(&path, MAX_PROJECT_FILE_BYTES).unwrap_or_default();
            if !existing.is_empty() && !existing.ends_with('\n') {
                existing.push('\n');
            }
            existing.push_str(word);
            existing.push('\n');
            if fs::write(&path, existing).is_err() {
                return false;
            }
            self.set_save_tier("dictionary", "project");
            return true;
        }
        self.user_added_words.insert(word.to_owned());
        self.set_save_tier("dictionary", "mine");
        true
    }

    pub fn user_added_words(&self) -> &HashSet<String> {
        &self.user_added_words
    }

    pub fn save_tier(&self, bucket: &str) -> String {
        let prefix = format!("{bucket}\t");
        self.settings
            .list(ids::WORKSPACE_SAVE_TIERS, WindowId(0))
            .into_iter()
            .find_map(|row| row.strip_prefix(&prefix).map(str::to_owned))
            .unwrap_or_else(|| "project".to_owned())
    }

    fn set_save_tier(&mut self, bucket: &str, tier: &str) {
        let prefix = format!("{bucket}\t");
        let mut rows: Vec<String> = self
            .settings
            .list(ids::WORKSPACE_SAVE_TIERS, WindowId(0))
            .into_iter()
            .filter(|row| !row.starts_with(&prefix))
            .collect();
        rows.push(format!("{prefix}{tier}"));
        let _ = self.settings.set(ids::WORKSPACE_SAVE_TIERS, rows);
    }

    pub fn inline_translate_to(&self, window: ShellWindowId) -> String {
        let wid = settings_window_id(window);
        let project_target = self.settings.text("translation.targetLanguage", wid);
        if !project_target.is_empty()
            && self
                .project_overrides
                .get(&window)
                .is_some_and(|set| set.contains("translation.targetLanguage"))
        {
            return project_target;
        }
        self.settings.text(ids::AI_INLINE_TRANSLATE_TO, wid)
    }

    pub fn project_overrides(&self, window: ShellWindowId) -> Vec<String> {
        let mut keys: Vec<String> = self
            .project_overrides
            .get(&window)
            .into_iter()
            .flatten()
            .cloned()
            .collect();
        keys.sort();
        keys
    }

    pub fn export_setup(&self, window: ShellWindowId) -> ExportSetup {
        let wid = settings_window_id(window);
        let active_doc = self
            .windows
            .get(&window)
            .and_then(ProjectWindowState::active_document);
        let active_path = active_doc.and_then(|d| self.store.destination(d));
        let name = active_path
            .and_then(|p| p.file_stem())
            .and_then(|s| s.to_str())
            .unwrap_or("Untitled")
            .to_owned();

        let choices = self.settings.list(ids::EXPORT_CHOICES, wid);
        let mut file_choice: Option<serde_json::Value> = None;
        let mut last_choice: Option<serde_json::Value> = None;
        for row in &choices {
            if let Some((key, json_str)) = row.split_once('\t')
                && let Ok(parsed) = serde_json::from_str::<serde_json::Value>(json_str)
            {
                if key.is_empty() {
                    last_choice = Some(parsed);
                } else if let Some(path) = active_path
                    && Path::new(key) == path
                {
                    file_choice = Some(parsed);
                }
            }
        }

        let user_or_project_format = self.settings.text(ids::EXPORT_FORMAT, wid);

        let (format, fps) = if let Some(ref fc) = file_choice {
            let fmt = fc
                .get("format")
                .and_then(|v| v.as_str())
                .map(normalize_legacy_export_format)
                .unwrap_or("srt")
                .to_owned();
            let fps = fc.get("fps").and_then(|v| v.as_f64());
            (fmt, fps)
        } else if !user_or_project_format.is_empty() {
            (
                normalize_legacy_export_format(&user_or_project_format).to_owned(),
                None,
            )
        } else if let Some(ref lc) = last_choice {
            let fmt = lc
                .get("format")
                .and_then(|v| v.as_str())
                .map(normalize_legacy_export_format)
                .unwrap_or("srt")
                .to_owned();
            let fps = lc.get("fps").and_then(|v| v.as_f64());
            (fmt, fps)
        } else {
            ("srt".to_owned(), None)
        };

        let project_merge_overlaps = self
            .project_root(window)
            .map(|root| {
                read_project_export_merge_overlaps(
                    &root.join(PROJECT_FOLDER_NAME).join("project.toml"),
                )
            })
            .unwrap_or(false);
        let merge_overlaps = file_choice
            .as_ref()
            .and_then(|v| v.get("mergeOverlaps").and_then(|b| b.as_bool()))
            .unwrap_or(project_merge_overlaps);
        let from_file_steps = active_doc
            .and_then(|d| self.file_export_steps.get(&d))
            .cloned()
            .unwrap_or_default();

        ExportSetup {
            name,
            extension: extension_for_export_format(&format).to_owned(),
            format,
            fps,
            merge_overlaps,
            from_file_steps,
        }
    }

    pub fn export_to(
        &mut self,
        window: ShellWindowId,
        destination: &Path,
        format: &str,
        steps: &[ExportStepConfig],
    ) -> ExportResult {
        let Some(doc) = self
            .windows
            .get(&window)
            .and_then(ProjectWindowState::active_document)
        else {
            return ExportResult {
                ok: false,
                steps_failed: false,
                steps: Vec::new(),
            };
        };
        let normalized_fmt = normalize_legacy_export_format(format);
        let mut step_results = Vec::new();
        let mut scale = 1.0_f64;
        let mut ran_step_ids = Vec::new();
        let mut failed = false;

        for step in steps.iter().filter(|s| s.on) {
            if failed {
                step_results.push(ExportStepResult {
                    id: step.id.clone(),
                    state: "notRun".to_owned(),
                    problem: String::new(),
                });
                continue;
            }
            if step.id == "transform-frame-rate" {
                if step.input_fps <= 0.0 || step.output_fps <= 0.0 {
                    failed = true;
                    step_results.push(ExportStepResult {
                        id: step.id.clone(),
                        state: "failed".to_owned(),
                        problem: "badFrameRate".to_owned(),
                    });
                    continue;
                }
                scale = step.input_fps / step.output_fps;
            }
            ran_step_ids.push(step.id.clone());
            step_results.push(ExportStepResult {
                id: step.id.clone(),
                state: "done".to_owned(),
                problem: String::new(),
            });
        }

        if failed {
            return ExportResult {
                ok: false,
                steps_failed: true,
                steps: step_results,
            };
        }

        let Some(session) = self.store.session(doc) else {
            return ExportResult {
                ok: false,
                steps_failed: false,
                steps: step_results,
            };
        };
        let mut out_text = String::new();
        for (idx, line) in session.document().lines().enumerate() {
            let start_ms =
                ((line.start.value.microseconds() as f64 / 1000.0) * scale).round() as i64;
            let end_ms = ((line.end.value.microseconds() as f64 / 1000.0) * scale).round() as i64;
            let text = String::from_utf8_lossy(&line.text);
            out_text.push_str(&format!(
                "{}\n{} --> {}\n{text}\n\n",
                idx + 1,
                format_srt_ms(start_ms),
                format_srt_ms(end_ms)
            ));
        }
        if let Some(parent) = destination.parent() {
            let _ = fs::create_dir_all(parent);
        }
        if fs::write(destination, out_text.as_bytes()).is_err() {
            return ExportResult {
                ok: false,
                steps_failed: false,
                steps: step_results,
            };
        }

        if !ran_step_ids.is_empty() {
            self.file_export_steps.insert(doc, ran_step_ids.clone());
            if let Some(session_mut) = self.store.session_mut(doc) {
                let filters_str = ran_step_ids
                    .iter()
                    .map(|id| match id.as_str() {
                        "transform-frame-rate" => "Transform Framerate",
                        other => other,
                    })
                    .collect::<Vec<_>>()
                    .join("|");
                session_mut.amend_script_info(b"Export Filters", filters_str.into_bytes());
            }
        }

        let updated_choices: Vec<String> = self
            .settings
            .list(ids::EXPORT_CHOICES, WindowId(0))
            .into_iter()
            .map(|row| {
                if let Some((key, json_str)) = row.split_once('\t')
                    && let Ok(mut parsed) = serde_json::from_str::<serde_json::Value>(json_str)
                {
                    if let Some(fmt) = parsed.get("format").and_then(|v| v.as_str()) {
                        let norm = normalize_legacy_export_format(fmt);
                        parsed["format"] = serde_json::Value::String(norm.to_owned());
                    }
                    if let Ok(compact) = serde_json::to_string(&parsed) {
                        return format!("{key}\t{compact}");
                    }
                }
                row
            })
            .collect();
        if !updated_choices.is_empty() {
            let _ = self.settings.set(ids::EXPORT_CHOICES, updated_choices);
        }
        let _ = normalized_fmt;
        ExportResult {
            ok: true,
            steps_failed: false,
            steps: step_results,
        }
    }

    pub fn save_document(&mut self, doc: DocumentId) -> bool {
        self.store.save_sync(doc, None, None, false).is_ok()
    }

    pub fn edit_first_line(&mut self, doc: DocumentId, text: &str) -> bool {
        let Some(session) = self.store.session_mut(doc) else {
            return false;
        };
        let Some(line_id) = session.document().lines().next().map(|l| l.id) else {
            return false;
        };
        let change = DraftChange {
            text: Some(text.as_bytes().to_vec()),
            ..DraftChange::default()
        };
        session.edit_draft(line_id, &change) && session.commit_draft()
    }

    fn create_window(&mut self) -> ShellWindowId {
        let id = ShellWindowId(self.next_window_id);
        self.next_window_id += 1;
        self.settings
            .open_window(settings_window_id(id), None, false);
        self.windows.insert(id, ProjectWindowState::new(id));
        id
    }

    fn bind_project_to_window(&mut self, window: ShellWindowId, canonical_root: PathBuf) {
        let toml_path = canonical_root
            .join(PROJECT_FOLDER_NAME)
            .join("project.toml");
        let trusted = is_folder_trusted(
            &canonical_root,
            &self.settings.list(ids::TRUST_FOLDERS, WindowId(0)),
        );
        let mut overrides = HashSet::new();
        let storage = if toml_path.is_file() {
            match load_project_file(&toml_path) {
                Ok(mem) => {
                    collect_project_override_keys(&toml_path, trusted, &mut overrides);
                    Some(mem)
                }
                Err(_) => None,
            }
        } else {
            None
        };
        let wid = settings_window_id(window);
        self.settings.set_project(wid, storage);
        self.settings.set_trusted(wid, trusted);
        self.project_overrides.insert(window, overrides);
        if let Some(win) = self.windows.get_mut(&window) {
            win.project_root = Some(canonical_root);
            win.offer_bar = None;
        }
        self.projects_changed_count += 1;
        self.refresh_discord_presence();
    }

    fn maybe_offer_or_bind_project(&mut self, window: ShellWindowId, file: &Path) {
        if self.project_root(window).is_some() {
            return;
        }
        let Some(root) = nearest_project_root(file) else {
            return;
        };
        let trusted_folders = self.settings.list(ids::TRUST_FOLDERS, WindowId(0));
        if is_folder_trusted(&root, &trusted_folders) {
            self.bind_project_to_window(window, root.clone());
            self.record_recent_project(root);
            return;
        }
        let name = project_display_name(&root);
        let mut args = FluentArgs::new();
        args.set("arg1", name.as_str());
        let text = self.i18n.format("project-this-file-is-in-the", &args);
        if let Some(win) = self.windows.get_mut(&window) {
            win.offer_bar = Some(ProjectOfferBarState {
                visible: true,
                folder: root.clone(),
                name: name.clone(),
                text,
            });
        }
        self.project_offered_events.push((window, root, name));
    }

    fn record_recent_project(&mut self, canonical_root: PathBuf) {
        self.recent_projects.retain(|p| p != &canonical_root);
        self.recent_projects.insert(0, canonical_root);
    }

    fn project_dictionary_words(&self, window: ShellWindowId) -> HashSet<String> {
        let Some(root) = self.project_root(window) else {
            return HashSet::new();
        };
        let path = root.join(PROJECT_FOLDER_NAME).join("dictionary.txt");
        let Some(text) = read_bounded_string(&path, MAX_PROJECT_FILE_BYTES) else {
            return HashSet::new();
        };
        text.lines()
            .map(|l| l.trim().to_owned())
            .filter(|l| !l.is_empty())
            .collect()
    }

    fn refresh_discord_presence(&mut self) {
        if !self.presence_enabled {
            self.discord_activity.clear();
            return;
        }
        let wid = settings_window_id(self.active_window);
        if !self.settings.boolean(ids::PRIVACY_DISCORD_PRESENCE, wid) {
            self.discord_activity.clear();
            return;
        }
        let user_choice = self
            .settings
            .text(ids::PRIVACY_DISCORD_PROJECT, WindowId(0));
        let effective_choice = self.settings.text(ids::PRIVACY_DISCORD_PROJECT, wid);
        if user_choice == "hide" || effective_choice == "hide" {
            self.discord_activity.clear();
            return;
        }
        let Some(win) = self.windows.get(&self.active_window) else {
            self.discord_activity.clear();
            return;
        };
        if let Some(doc) = win.active_document() {
            let name = self
                .store
                .destination(doc)
                .and_then(|p| p.file_name())
                .and_then(|n| n.to_str())
                .unwrap_or("Untitled");
            self.discord_activity = format!("Editing {name}");
        } else {
            self.discord_activity.clear();
        }
    }
}

fn settings_window_id(window: ShellWindowId) -> WindowId {
    WindowId(window.0 as u32)
}

fn collect_project_override_keys(toml_path: &Path, trusted: bool, out: &mut HashSet<String>) {
    let Some(text) = read_bounded_string(toml_path, MAX_PROJECT_FILE_BYTES) else {
        return;
    };
    let mut section = String::new();
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(inner) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            section = inner.trim().to_owned();
            continue;
        }
        if let Some((key, _)) = line.split_once('=') {
            let k = key.trim();
            if section.is_empty() || k == "version" {
                continue;
            }
            let full = format!("{section}.{k}");
            if let Some(def) = find_setting(&full)
                && project_may_set(def, trusted)
            {
                out.insert(full);
            }
        }
    }
}

fn read_project_export_merge_overlaps(toml_path: &Path) -> bool {
    let Some(text) = read_bounded_string(toml_path, MAX_PROJECT_FILE_BYTES) else {
        return false;
    };
    let mut in_export = false;
    for raw in text.lines() {
        let line = raw.trim();
        if line.is_empty() || line.starts_with('#') {
            continue;
        }
        if let Some(inner) = line.strip_prefix('[').and_then(|s| s.strip_suffix(']')) {
            in_export = inner.trim() == "export";
            continue;
        }
        if in_export
            && let Some((key, val)) = line.split_once('=')
            && key.trim() == "mergeOverlaps"
        {
            return val.trim() == "true";
        }
    }
    false
}

fn format_srt_ms(ms: i64) -> String {
    let ms = ms.max(0);
    let hours = ms / 3_600_000;
    let minutes = (ms / 60_000) % 60;
    let seconds = (ms / 1_000) % 60;
    let millis = ms % 1_000;
    format!("{hours:02}:{minutes:02}:{seconds:02},{millis:03}")
}
