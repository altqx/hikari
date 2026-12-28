use std::cell::RefCell;
use std::collections::HashMap;
use std::env;
use std::fs::{self, File};
use std::io::{self, Read as _};
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex, PoisonError};

use gpui::App;
use hikari_ai::review_controller::ReviewController;
use hikari_api::{
    AI_EXCLUDE_DEFAULTS, APP_SETTINGS, AiReviewHost, AppPlaces, AttachedMotionTrack, DocumentHost,
    FileHost, FontHost, GrammarFinding, GrammarHost, GrammarHostError, Kept, KeptFiles, MotionHost,
    MotionTrackKind, NODE_GRAPH_FOLDER, OpenDocumentOutcome, PresenceHost, ProjectHost,
    ProjectList, ProjectState, ReloadDocumentOutcome, SettingInfo, SettingRefusal, SettingsHost,
    SpellingHost, SpellingHostError, StagedFile, TranslationHost, WorkspaceDocument, WorkspaceHost,
};
use hikari_document::{
    ContentId, DocumentId, DocumentSession, Selection, SubtitleDocument, atomic_write,
};
use hikari_fonts::FontServicePort;
use hikari_hss_session::GeneratedView;
use hikari_hunspell::hunspell_spelling_loader;
use hikari_i18n::FluentArgs;
use hikari_plugin_protocol::registry::{Source, load_registry};
use hikari_seams::{
    ServiceError, SpellCheckStatus as SeamsSpellCheckStatus, SpellChecker as SeamsSpellChecker,
    SpellMark as SeamsSpellMark, SpellMarkKind as SeamsSpellMarkKind,
    SpellWordTier as SeamsSpellWordTier,
};
use hikari_settings::{
    SETTING_DEFINITIONS, SettingDefinition, SettingDisposition, SettingType, SettingValue,
    SettingsStorage as _, UNREAD_SETTINGS, UserFolder, UserFolderEnv, WindowId, catalogue_label,
    find_setting, ids, load_project_file,
};
use hikari_shell::{
    OpenProject, ProjectsHandle, SettingsHandle, WorkspaceHandle, active_project, document_project,
    document_settings_window,
};
use hikari_spelling::{
    SpellChecker as CoreSpellChecker, SpellMarkKind as CoreSpellMarkKind, SpellMarks, SpellScratch,
    SpellStatus, legacy_spelling_text,
};
use hikari_spelling_ui::{GrammarServiceHandle, SpellingServiceHandle};
use hikari_subtitle::SubtitleFormat;
use hikari_tools::translation_project::honya_folder_for_document;
use hikari_vcs_panel::source_control::UNREADABLE_SETTINGS;
use hikari_workspace::OpenEntryPoint;
use serde_json::{Value, json};

use super::commands::dispatch_in_main_window;
use super::slow::{Done, SlowWork, Wanted};
use super::{AfterCallQueue, AppApi, with_i18n};
use crate::background_open::BackgroundOpenHandle;
use crate::{AUTOMATION_INCLUDE_ENV, dictionary_folders};

pub(super) struct DocumentsPort {
    pub(super) documents: Vec<WorkspaceDocument>,
    pub(super) editing_target: Option<DocumentId>,
    pub(super) reference: Option<DocumentId>,
    pub(super) sessions: HashMap<DocumentId, DocumentSession>,
    /// With the revision they are for, or `None` when they are from before an edit.
    pub(super) generated: HashMap<DocumentId, (Option<u64>, GeneratedView)>,
}

impl DocumentHost for DocumentsPort {
    fn documents(&self) -> Vec<WorkspaceDocument> {
        self.documents.clone()
    }

    fn editing_target(&self) -> Option<DocumentId> {
        self.editing_target
    }

    fn reference(&self) -> Option<DocumentId> {
        self.reference
    }

    fn session(&self, document: DocumentId) -> Option<&DocumentSession> {
        self.sessions.get(&document)
    }

    fn session_mut(&mut self, document: DocumentId) -> Option<&mut DocumentSession> {
        self.sessions.get_mut(&document)
    }

    fn generated(&self, document: DocumentId) -> Option<GeneratedView> {
        let (made_for, view) = self.generated.get(&document)?;
        let session = self.sessions.get(&document)?;
        let is_current = *made_for == Some(session.revision()) && session.draft_line().is_none();
        let view = view.clone();
        Some(if is_current { view } else { view.outdated() })
    }

    fn select(&mut self, document: DocumentId, selection: Selection) -> bool {
        let Some(session) = self.sessions.get_mut(&document) else {
            return false;
        };
        if self.editing_target == Some(document) {
            return session.move_selection(selection);
        }
        session.set_selection(selection);
        true
    }

    fn committed(&mut self, _document: DocumentId) {}
}

pub(super) struct ReviewPort {
    pub(super) controller: Arc<ReviewController>,
}

fn read_bounded(path: &str, limit: usize) -> Option<Vec<u8>> {
    hikari_api::read_regular_file_bounded(Path::new(path), limit).ok()
}

pub(super) struct FilesPort<'a, 'b>(pub(super) AppCell<'a, 'b>);

impl FileHost for FilesPort<'_, '_> {
    fn read(&self, path: &str, at_most: usize) -> Option<Vec<u8>> {
        read_bounded(path, at_most)
    }

    fn write(&mut self, path: &str, bytes: &[u8]) -> bool {
        let target = fs::canonicalize(path).unwrap_or_else(|_| PathBuf::from(path));
        atomic_write(&target, bytes, None).is_ok()
    }

    fn app_places(&self) -> AppPlaces {
        self.0.read(app_places)
    }
}

/// Where no plugin may write, whatever folders the user gave it.
fn app_places(cx: &App) -> AppPlaces {
    let projects = cx
        .try_global::<ProjectsHandle>()
        .into_iter()
        .flat_map(|projects| projects.0.read(cx).roots())
        .map(Path::to_path_buf)
        .collect();
    let app_api = cx.global::<AppApi>();
    let mut own = program_places();
    own.extend(git_settings(&app_api.folders));
    own.push(UserFolder::locate(&app_api.folders).cache().to_path_buf());
    let mut places = AppPlaces {
        own,
        projects,
        ..AppPlaces::default()
    };
    if let Some(folder) = &app_api.user_folder {
        add_user_places(folder, &mut places);
    }
    places
}

fn program_places() -> Vec<PathBuf> {
    let beside_program = env::current_exe()
        .ok()
        .and_then(|exe| exe.parent().map(Path::to_path_buf))
        .into_iter()
        .flat_map(|folder| [folder.join("../share/hikarisub"), folder]);
    ["APPIMAGE", AUTOMATION_INCLUDE_ENV]
        .into_iter()
        .filter_map(env::var_os)
        .filter(|value| !value.is_empty())
        .map(PathBuf::from)
        .chain(beside_program)
        .collect()
}

fn git_settings(env: &UserFolderEnv) -> impl Iterator<Item = PathBuf> {
    let home = env.home.as_deref().map(Path::new);
    let config = env
        .xdg_config_home
        .as_deref()
        .map(PathBuf::from)
        .or_else(|| home.map(|home| home.join(".config")));
    home.map(|home| home.join(".gitconfig"))
        .into_iter()
        .chain(config.map(|config| config.join("git")))
}

fn add_user_places(folder: &Path, places: &mut AppPlaces) {
    let plugins_in_development = load_registry(&folder.join("plugins.json"))
        .unwrap_or_default()
        .into_values()
        .filter(|plugin| plugin.source == Source::Dev && !plugin.path.is_empty())
        .map(|plugin| PathBuf::from(plugin.path));
    places.own.extend(plugins_in_development);
    places.own.push(folder.to_path_buf());
    places.graph_library = Some(folder.join(NODE_GRAPH_FOLDER));
    places.plugin_data = vec![
        folder.join("plugin-data"),
        folder.join("cache").join("plugins"),
    ];
}

fn project_state(project: OpenProject) -> ProjectState {
    ProjectState {
        name: project.name,
        root: project.root.to_string_lossy().into_owned(),
        trusted: project.trusted,
    }
}

pub(super) struct PresencePort<'a, 'b>(pub(super) AppCell<'a, 'b>);

impl PresenceHost for PresencePort<'_, '_> {
    fn set_plugin_text(&mut self, plugin: &str, text: &str) {
        self.0
            .update(|cx| crate::presence::set_plugin_text(plugin, text, cx));
    }
}

pub(super) struct FontsPort<'a, 'b> {
    pub(super) cx: AppCell<'a, 'b>,
    pub(super) service: Option<Arc<dyn FontServicePort>>,
}

impl FontHost for FontsPort<'_, '_> {
    fn service(&self) -> Option<&dyn FontServicePort> {
        self.service.as_deref()
    }

    fn project_font_folders(&self, document: Option<DocumentId>) -> Vec<PathBuf> {
        self.cx.read(|cx| {
            let project = document
                .and_then(|id| document_project(id, cx))
                .or_else(|| active_project(cx));
            project
                .map(|p| hikari_workspace::project_file::ProjectFile::open(&p.root).font_folders())
                .unwrap_or_default()
        })
    }
}

struct ScopedSpellChecker {
    checker: Mutex<CoreSpellChecker>,
}

impl SeamsSpellChecker for ScopedSpellChecker {
    fn ready(&self) -> bool {
        self.checker
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .ready()
    }

    fn generation(&self) -> u64 {
        0
    }

    fn check_word(&self, word: &str) -> bool {
        self.checker
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .check_word(word, true)
    }

    fn check_text_into(
        &self,
        text: &str,
        format: SubtitleFormat,
        check_spelling: bool,
        wait: bool,
        out: &mut Vec<SeamsSpellMark>,
    ) -> SeamsSpellCheckStatus {
        let mut scratch = SpellScratch::new();
        let mut local = SpellMarks::default();
        let spelling_text = legacy_spelling_text(true);
        let status = self
            .checker
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .editor_marks_into(text, format, &spelling_text, wait, &mut scratch, &mut local);
        for mark in local.marks {
            if !check_spelling && matches!(mark.kind, CoreSpellMarkKind::Misspell(_)) {
                continue;
            }
            out.push(SeamsSpellMark {
                range: mark.range,
                kind: match mark.kind {
                    CoreSpellMarkKind::Misspell(_) => SeamsSpellMarkKind::Misspelled,
                    CoreSpellMarkKind::Bracket => SeamsSpellMarkKind::BracketError,
                },
            });
        }
        match status {
            hikari_spelling::SpellCheckStatus::Ready => SeamsSpellCheckStatus::Ready,
            hikari_spelling::SpellCheckStatus::Pending => SeamsSpellCheckStatus::Pending,
        }
    }

    fn suggestions(&self, word: &str, neighbours: &[&str], max: usize) -> Vec<String> {
        let mut list = self
            .checker
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .suggestions(word, neighbours);
        if max > 0 && list.len() > max {
            list.truncate(max);
        }
        list
    }

    fn add_word(&self, _word: &str, _tier: SeamsSpellWordTier) -> bool {
        false
    }

    fn remove_word(&self, _word: &str, _tier: SeamsSpellWordTier) -> bool {
        false
    }

    fn available_languages(&self) -> Vec<String> {
        self.checker
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .available_languages()
    }

    fn active_language(&self) -> Option<String> {
        self.checker
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .active_language()
            .map(ToOwned::to_owned)
    }

    fn set_language(&self, _lang: &str) -> Result<(), ServiceError> {
        Err(ServiceError::new("scoped spell checker is read-only"))
    }
}

pub(super) struct SpellingPort<'a, 'b> {
    pub(super) cx: AppCell<'a, 'b>,
}

impl SpellingHost for SpellingPort<'_, '_> {
    fn active_language(&self) -> Option<String> {
        self.cx.read(|cx| {
            let handle = cx.try_global::<SpellingServiceHandle>()?;
            handle.0.read(cx).service_adapter().active_language()
        })
    }

    fn available_languages(&self) -> Vec<String> {
        self.cx.read(|cx| {
            let Some(handle) = cx.try_global::<SpellingServiceHandle>() else {
                return Vec::new();
            };
            handle.0.read(cx).available_languages()
        })
    }

    fn checker_for(
        &self,
        language: Option<&str>,
    ) -> Result<Arc<dyn SeamsSpellChecker>, SpellingHostError> {
        let (
            has_backend,
            ready,
            active,
            available,
            adapter,
            user_folder,
            project_words,
            plugin_dicts,
        ) = self.cx.read(|cx| {
            let user_folder = cx
                .try_global::<AppApi>()
                .and_then(|a| a.user_folder.clone());
            let Some(handle) = cx.try_global::<SpellingServiceHandle>() else {
                return (
                    false,
                    false,
                    None,
                    Vec::new(),
                    None,
                    user_folder,
                    PathBuf::new(),
                    Vec::new(),
                );
            };
            let entity = handle.0.read(cx);
            let adapter = entity.service_adapter();
            let (project_words, plugin_dicts) = entity.shared().with_lock(|c| {
                (
                    c.project_words().to_path_buf(),
                    c.plugin_dictionaries().to_vec(),
                )
            });
            (
                entity.has_backend(),
                entity.ready(),
                adapter.active_language(),
                entity.available_languages(),
                Some(adapter),
                user_folder,
                project_words,
                plugin_dicts,
            )
        });
        if !has_backend {
            return Err(SpellingHostError::Unavailable(
                "Hunspell spelling backend is not built in.".to_owned(),
            ));
        }
        let Some(adapter) = adapter else {
            return Err(SpellingHostError::Unavailable(
                "Spelling service is not available.".to_owned(),
            ));
        };
        if let Some(requested) = language
            && active.as_deref() != Some(requested)
        {
            if !available.iter().any(|l| l == requested) {
                return Err(SpellingHostError::UnknownLanguage {
                    requested: requested.to_owned(),
                    available,
                });
            }
            let folders = dictionary_folders(user_folder.as_deref());
            let mut checker = CoreSpellChecker::new(folders, Some(hunspell_spelling_loader()));
            checker.set_project_words(project_words);
            checker.set_plugin_dictionaries(plugin_dicts);
            if checker.initialize(requested) != SpellStatus::Ready {
                return Err(SpellingHostError::UnknownLanguage {
                    requested: requested.to_owned(),
                    available,
                });
            }
            return Ok(Arc::new(ScopedSpellChecker {
                checker: Mutex::new(checker),
            }));
        }
        if !ready {
            return Err(SpellingHostError::Unavailable(
                "No spelling dictionary is currently loaded.".to_owned(),
            ));
        }
        Ok(adapter)
    }
}

fn canonical_grammar_dialect(raw: &str) -> Option<&'static str> {
    let normalized = raw.trim().replace('-', "_").to_ascii_lowercase();
    match normalized.as_str() {
        "american" | "en_us" | "us" => Some("American"),
        "british" | "en_gb" | "en_uk" | "uk" | "gb" => Some("British"),
        "canadian" | "en_ca" | "ca" => Some("Canadian"),
        "australian" | "en_au" | "au" => Some("Australian"),
        _ => None,
    }
}

pub(super) struct GrammarPort<'a, 'b> {
    pub(super) cx: AppCell<'a, 'b>,
    pub(super) slow: &'a RefCell<SlowWork>,
}

impl GrammarHost for GrammarPort<'_, '_> {
    fn dialect(&self) -> Option<String> {
        self.cx.read(|cx| {
            let handle = cx.try_global::<GrammarServiceHandle>()?;
            let entity = handle.0.read(cx);
            entity
                .grammar_on()
                .then(|| {
                    entity
                        .dialect()
                        .harper_name()
                        .unwrap_or_default()
                        .to_owned()
                })
                .filter(|d| !d.is_empty())
        })
    }

    fn check_texts(
        &mut self,
        texts: &[String],
        dialect: Option<&str>,
    ) -> Result<Option<Vec<Vec<GrammarFinding>>>, GrammarHostError> {
        let info = self.cx.read(|cx| {
            let handle = cx.try_global::<GrammarServiceHandle>()?;
            let entity = handle.0.read(cx);
            Some((
                entity.grammar_on(),
                entity
                    .dialect()
                    .harper_name()
                    .unwrap_or_default()
                    .to_owned(),
                entity.backend(),
            ))
        });
        let Some((grammar_on, current_dialect, backend)) = info else {
            return Err(GrammarHostError::Unavailable(
                "Grammar service is not available.".to_owned(),
            ));
        };
        if !grammar_on {
            return Err(GrammarHostError::Disabled(
                "Grammar checking is turned off in Settings.".to_owned(),
            ));
        }
        if let Some(requested) = dialect {
            let requested_canon = canonical_grammar_dialect(requested);
            let current_canon = canonical_grammar_dialect(&current_dialect);
            let matches = match (requested_canon, current_canon) {
                (Some(req), Some(cur)) => req == cur,
                _ => requested.eq_ignore_ascii_case(&current_dialect),
            };
            if !matches {
                return Err(GrammarHostError::Unavailable(format!(
                    "Grammar checker is configured for dialect \"{current_dialect}\", not \"{requested}\"."
                )));
            }
        }
        if texts.is_empty() {
            return Ok(Some(Vec::new()));
        }
        let wanted = Wanted::Grammar {
            texts: texts.to_vec(),
            backend,
        };
        match self.slow.borrow_mut().ask(wanted) {
            Some(Done::Grammar(Ok(findings))) => Ok(Some(findings)),
            Some(Done::Grammar(Err(msg))) => Err(GrammarHostError::Failed(msg)),
            _ => Ok(None),
        }
    }
}

#[cfg(test)]
mod dialect_tests {
    use super::canonical_grammar_dialect;

    #[test]
    fn canonical_grammar_dialect_maps_bcp47_posix_and_harper_names() {
        for (input, expected) in [
            ("en_US", Some("American")),
            ("en-US", Some("American")),
            ("American", Some("American")),
            ("en_GB", Some("British")),
            ("en-gb", Some("British")),
            ("British", Some("British")),
            ("en_CA", Some("Canadian")),
            ("en-CA", Some("Canadian")),
            ("en_AU", Some("Australian")),
            ("en-AU", Some("Australian")),
            ("fr_FR", None),
        ] {
            assert_eq!(canonical_grammar_dialect(input), expected, "input={input}");
        }
    }
}

const MAX_MOTION_SCAN_DEPTH: usize = 2;
const MAX_MOTION_SCAN_FILES: usize = 64;
const MAX_MOTION_FILE_BYTES: usize = 4 * 1024 * 1024;

pub(super) struct MotionPort<'a, 'b> {
    pub(super) cx: AppCell<'a, 'b>,
}

fn is_motion_file_extension(path: &Path) -> bool {
    path.extension()
        .and_then(|e| e.to_str())
        .is_some_and(|ext| {
            matches!(
                ext.to_ascii_lowercase().as_str(),
                "txt" | "ae" | "mocha" | "pin" | "track"
            )
        })
}

fn scan_project_motion_files(
    root: &Path,
    dir: &Path,
    kept: &KeptFiles<fn(&Path) -> ProjectList>,
    depth: usize,
    out: &mut Vec<AttachedMotionTrack>,
) {
    if depth > MAX_MOTION_SCAN_DEPTH || out.len() >= MAX_MOTION_SCAN_FILES {
        return;
    }
    let Ok(entries) = fs::read_dir(dir) else {
        return;
    };
    let mut paths: Vec<PathBuf> = entries.flatten().map(|e| e.path()).collect();
    paths.sort();
    for path in paths {
        if out.len() >= MAX_MOTION_SCAN_FILES {
            break;
        }
        let Ok(meta) = fs::symlink_metadata(&path) else {
            continue;
        };
        if meta.file_type().is_symlink() {
            continue;
        }
        let is_dir = meta.file_type().is_dir();
        if kept.look_at(&path, is_dir) != Kept::No {
            continue;
        }
        if is_dir {
            scan_project_motion_files(root, &path, kept, depth + 1, out);
            continue;
        }
        if !meta.file_type().is_file()
            || !is_motion_file_extension(&path)
            || meta.len() > MAX_MOTION_FILE_BYTES as u64
        {
            continue;
        }
        let Ok(file) = File::open(&path) else {
            continue;
        };
        let Ok(opened_meta) = file.metadata() else {
            continue;
        };
        if !opened_meta.file_type().is_file() || opened_meta.len() > MAX_MOTION_FILE_BYTES as u64 {
            continue;
        }
        let mut bytes = Vec::new();
        if file
            .take(MAX_MOTION_FILE_BYTES as u64 + 1)
            .read_to_end(&mut bytes)
            .is_err()
            || bytes.len() > MAX_MOTION_FILE_BYTES
        {
            continue;
        }
        let kind = if let Some(pin) = hikari_visual_tools::parse_power_pin(&bytes) {
            MotionTrackKind::PowerPin(pin)
        } else if let Some(track) = hikari_motion_data::parse(&bytes) {
            MotionTrackKind::AfterEffects(track)
        } else {
            continue;
        };
        let rel = path
            .strip_prefix(root)
            .map(|p| p.to_string_lossy().replace('\\', "/"))
            .unwrap_or_else(|_| {
                path.file_name()
                    .map(|n| n.to_string_lossy().into_owned())
                    .unwrap_or_default()
            });
        out.push(AttachedMotionTrack {
            id: format!("file:{rel}"),
            name: rel,
            source: "project_file".to_owned(),
            first_frame: None,
            kind,
        });
    }
}

impl MotionHost for MotionPort<'_, '_> {
    fn tracks(
        &self,
        _document: DocumentId,
        authorized_project: Option<&Path>,
    ) -> Vec<AttachedMotionTrack> {
        let Some(root) = authorized_project else {
            return Vec::new();
        };
        let Ok(canon_root) = fs::canonicalize(root) else {
            return Vec::new();
        };
        let mut globs: Vec<String> = AI_EXCLUDE_DEFAULTS
            .iter()
            .map(|g| (*g).to_owned())
            .collect();
        self.cx.read(|cx| {
            if let Some(settings) = cx.try_global::<SettingsHandle>()
                && let Some(def) = find_setting(ids::AI_EXCLUDE)
                && let Some(SettingValue::List(extra)) =
                    Some(settings.0.read(cx).hub().value(def, WindowId::YOURS))
            {
                globs.extend(extra);
            }
        });
        let kept = KeptFiles::new(
            globs,
            vec![root.to_path_buf(), canon_root.clone()],
            project_list as fn(&Path) -> ProjectList,
        );
        let mut out = Vec::new();
        scan_project_motion_files(&canon_root, &canon_root, &kept, 0, &mut out);
        out
    }
}

pub(super) struct ProjectPort<'a, 'b>(pub(super) AppCell<'a, 'b>);

impl ProjectHost for ProjectPort<'_, '_> {
    fn project(&self) -> Option<ProjectState> {
        self.0.read(active_project).map(project_state)
    }

    fn project_of(&self, document: DocumentId) -> Option<ProjectState> {
        self.0
            .read(|cx| document_project(document, cx))
            .map(project_state)
    }

    fn kept_from_ai(&self, folder: &Path) -> ProjectList {
        project_list(folder)
    }

    fn unreadable_settings(&self, settings_file: &Path) -> String {
        let mut args = FluentArgs::new();
        args.set("path", settings_file.to_string_lossy());
        self.0
            .read(|cx| with_i18n(cx, |i18n| i18n.format(UNREADABLE_SETTINGS, &args)))
    }
}

pub(super) struct WorkspacePort<'a, 'b> {
    pub(super) cx: AppCell<'a, 'b>,
    pub(super) after: AfterCallQueue,
    pub(super) slow: &'a RefCell<SlowWork>,
}

impl WorkspaceHost for WorkspacePort<'_, '_> {
    fn activate_document(&mut self, document: DocumentId) -> bool {
        let state = self.cx.read(|cx| {
            let ws = cx.try_global::<WorkspaceHandle>()?.0.read(cx);
            if !ws.open_documents().contains(&document) {
                return None;
            }
            Some(ws.active_document() == Some(document))
        });
        match state {
            Some(true) => true,
            Some(false) => {
                self.after.borrow_mut().push(Box::new(move |cx| {
                    if let Some(ws) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) {
                        ws.update(cx, |ws, cx| {
                            ws.set_active(document, cx);
                        });
                    }
                }));
                true
            }
            None => false,
        }
    }

    fn open_file(&mut self, path: &Path) -> OpenDocumentOutcome {
        let canon = fs::canonicalize(path).unwrap_or_else(|_| path.to_path_buf());
        let existing = self.cx.read(|cx| {
            let ws = cx.try_global::<WorkspaceHandle>()?.0.read(cx);
            ws.open_documents().iter().copied().find(|&id| {
                ws.destination(id).is_some_and(|dest| {
                    fs::canonicalize(dest).unwrap_or_else(|_| dest.to_path_buf()) == canon
                })
            })
        });
        if let Some(document) = existing {
            self.activate_document(document);
            return OpenDocumentOutcome::Opened {
                document,
                already_open: true,
            };
        }
        let has_opener = self.cx.read(|cx| cx.has_global::<BackgroundOpenHandle>());
        if !has_opener {
            return OpenDocumentOutcome::Failed(
                "Document opening is not available on this host.".to_owned(),
            );
        }
        let target = canon.clone();
        self.after.borrow_mut().push(Box::new(move |cx| {
            if let Some(handle) = cx.try_global::<BackgroundOpenHandle>().map(|h| h.0.clone()) {
                handle.update(cx, |service, cx| {
                    service.open_file(target, OpenEntryPoint::FileOpen, cx);
                });
            }
        }));
        OpenDocumentOutcome::Queued {
            path: canon.to_string_lossy().into_owned(),
        }
    }

    fn reload_document(
        &mut self,
        document: DocumentId,
        force: bool,
    ) -> Option<ReloadDocumentOutcome> {
        match self
            .slow
            .borrow_mut()
            .ask(Wanted::ReloadDocument { document, force })
        {
            Some(Done::ReloadDocument(outcome)) => Some(outcome),
            _ => None,
        }
    }
}

/// What the Project in `folder` keeps from AI. Its local list goes before the shared one.
pub(crate) fn project_list(folder: &Path) -> ProjectList {
    if let Some(file) = settings_set_aside(folder) {
        return ProjectList::Unreadable(file);
    }
    let mut is_project = false;
    let mut found = None;
    for name in ["project.local.toml", "project.toml"] {
        let file = folder.join(".hikari").join(name);
        if fs::symlink_metadata(&file).is_err_and(|e| is_absent(&e)) {
            continue;
        }
        is_project = true;
        let Ok(settings) = load_project_file(&file) else {
            return ProjectList::Unreadable(file);
        };
        let list = find_setting(ids::AI_EXCLUDE).and_then(|setting| settings.read(setting));
        if let (None, Some(SettingValue::List(globs))) = (&found, list) {
            found = Some(globs);
        }
    }
    if is_project {
        ProjectList::Globs(found.unwrap_or_default())
    } else {
        ProjectList::NoProject
    }
}

/// A settings file that couldn't be read, moved out of the way by a HikariSub up to beta.7.
fn settings_set_aside(folder: &Path) -> Option<PathBuf> {
    let files = fs::read_dir(folder.join(".hikari")).ok()?;
    files.flatten().map(|file| file.path()).find(|path| {
        let name = path.file_name().unwrap_or_default().to_string_lossy();
        ["project.toml.broken", "project.local.toml.broken"]
            .iter()
            .any(|set_aside| name.starts_with(set_aside))
    })
}

fn is_absent(error: &io::Error) -> bool {
    matches!(
        error.kind(),
        io::ErrorKind::NotFound | io::ErrorKind::NotADirectory
    )
}

pub(super) struct TranslationPort<'a, 'b> {
    pub(super) cx: AppCell<'a, 'b>,
    pub(super) paths: HashMap<DocumentId, PathBuf>,
}

impl TranslationHost for TranslationPort<'_, '_> {
    fn project_folder(&self, id: DocumentId, document: &SubtitleDocument) -> Option<String> {
        self.cx.read(|cx| {
            let settings = cx.try_global::<SettingsHandle>()?.0.read(cx);
            let project = document_project(id, cx);
            honya_folder_for_document(
                settings.hub(),
                document_settings_window(id, cx),
                project.as_ref().map(|project| project.root.as_path()),
                document,
                self.paths.get(&id).map(PathBuf::as_path),
            )
            .map(|folder| folder.to_string_lossy().into_owned())
        })
    }
}

impl AiReviewHost for ReviewPort {
    fn stage_file(&mut self, file: StagedFile<'_>) {
        self.controller.with_review_mut(|review| {
            review.stage_file(
                file.caller_id,
                file.caller_label,
                file.path,
                file.name,
                file.before,
                file.after,
            );
        });
        self.controller.notify_current_changed();
    }

    fn staged(&self, path: &str) -> Option<Vec<u8>> {
        self.controller
            .with_review(|review| review.staged(path).map(<[u8]>::to_vec))
    }

    fn has_pending_document_edits(&self, document: DocumentId, session: &DocumentSession) -> bool {
        self.controller.waiting(document, session) > 0
    }

    fn record_document_edit(
        &mut self,
        document: DocumentId,
        caller_id: &str,
        caller_label: &str,
        name: &str,
        before: &SubtitleDocument,
        previous: ContentId,
        session: &DocumentSession,
    ) {
        self.controller.record(
            document,
            caller_id,
            caller_label,
            name,
            before,
            previous,
            session,
        );
    }
}

fn is_offered(def: &SettingDefinition) -> bool {
    def.disposition == SettingDisposition::Mapped && !UNREAD_SETTINGS.contains(&def.id)
}

fn offered_setting(id: &str) -> Option<&'static SettingDefinition> {
    find_setting(id).filter(|def| is_offered(def))
}

fn setting_type_name(ty: SettingType) -> &'static str {
    match ty {
        SettingType::Bool => "boolean",
        SettingType::Int => "integer",
        SettingType::String => "string",
        SettingType::StringList => "stringList",
    }
}

fn with_numbered_places(label: &str) -> String {
    let mut shown = label.to_owned();
    for place in 1..=9 {
        for pattern in [format!("{{$arg{place}}}"), format!("{{ $arg{place} }}")] {
            shown = shown.replace(&pattern, &format!("%{place}"));
        }
    }
    shown
}

fn setting_value_to_json(val: &SettingValue) -> Value {
    match val {
        SettingValue::Bool(b) => Value::Bool(*b),
        SettingValue::Int(i) => Value::from(*i),
        SettingValue::Text(s) => Value::String(s.clone()),
        SettingValue::List(list) => Value::Array(list.iter().cloned().map(Value::String).collect()),
    }
}

fn json_to_setting_value(ty: SettingType, val: &Value) -> Option<SettingValue> {
    match ty {
        SettingType::Bool => val.as_bool().map(SettingValue::Bool),
        SettingType::Int => val.as_i64().map(SettingValue::Int),
        SettingType::String => val.as_str().map(|s| SettingValue::Text(s.to_owned())),
        SettingType::StringList => val.as_array().and_then(|arr| {
            arr.iter()
                .map(|v| v.as_str().map(str::to_owned))
                .collect::<Option<Vec<_>>>()
                .map(SettingValue::List)
        }),
    }
}

#[derive(Clone, Copy)]
pub(super) struct AppCell<'a, 'b>(&'a RefCell<&'b mut App>);

impl<'a, 'b> AppCell<'a, 'b> {
    pub(super) fn new(cell: &'a RefCell<&'b mut App>) -> Self {
        Self(cell)
    }

    pub(super) fn read<R>(&self, f: impl FnOnce(&App) -> R) -> R {
        let cx = self.0.borrow();
        f(&cx)
    }

    pub(super) fn update<R>(&self, f: impl FnOnce(&mut App) -> R) -> R {
        let mut cx = self.0.borrow_mut();
        f(&mut cx)
    }
}

pub(super) struct SettingsPort<'a, 'b> {
    pub(super) cx: AppCell<'a, 'b>,
    pub(super) after: AfterCallQueue,
}

fn humanize_setting_word(word: &str) -> String {
    let lower = word.to_ascii_lowercase();
    match lower.as_str() {
        "ai" => "AI".to_owned(),
        "api" => "API".to_owned(),
        "ass" => "ASS".to_owned(),
        "bom" => "BOM".to_owned(),
        "cjk" => "CJK".to_owned(),
        "cli" => "CLI".to_owned(),
        "cpl" => "CPL".to_owned(),
        "cps" => "CPS".to_owned(),
        "fps" => "FPS".to_owned(),
        "gpu" => "GPU".to_owned(),
        "hss" => "HSS".to_owned(),
        "http" => "HTTP".to_owned(),
        "id" => "ID".to_owned(),
        "ids" => "IDs".to_owned(),
        "json" => "JSON".to_owned(),
        "ltr" => "LTR".to_owned(),
        "mcp" => "MCP".to_owned(),
        "mfa" => "MFA".to_owned(),
        "mkv" => "MKV".to_owned(),
        "ms" => "ms".to_owned(),
        "os" => "OS".to_owned(),
        "png" => "PNG".to_owned(),
        "qc" => "QC".to_owned(),
        "rgb" => "RGB".to_owned(),
        "rgba" => "RGBA".to_owned(),
        "rpc" => "RPC".to_owned(),
        "rtl" => "RTL".to_owned(),
        "sdh" => "SDH".to_owned(),
        "srt" => "SRT".to_owned(),
        "srv3" => "SRV3".to_owned(),
        "tls" => "TLS".to_owned(),
        "ttml" => "TTML".to_owned(),
        "ui" => "UI".to_owned(),
        "url" => "URL".to_owned(),
        "urls" => "URLs".to_owned(),
        "utf" | "utf8" => "UTF-8".to_owned(),
        "vcs" => "VCS".to_owned(),
        "vtt" => "VTT".to_owned(),
        _ => {
            let mut chars = lower.chars();
            match chars.next() {
                Some(first) => {
                    let mut out = String::with_capacity(lower.len());
                    out.extend(first.to_uppercase());
                    out.push_str(chars.as_str());
                    out
                }
                None => String::new(),
            }
        }
    }
}

fn split_identifier_words(ident: &str) -> Vec<String> {
    let mut words = Vec::new();
    let mut cur = String::new();
    let chars: Vec<char> = ident.chars().collect();
    for (i, &ch) in chars.iter().enumerate() {
        if ch == '_' || ch == '-' {
            if !cur.is_empty() {
                words.push(humanize_setting_word(&cur));
                cur.clear();
            }
            continue;
        }
        let prev_lower = i > 0 && chars[i - 1].is_ascii_lowercase();
        let next_lower = i + 1 < chars.len() && chars[i + 1].is_ascii_lowercase();
        if ch.is_ascii_uppercase() && !cur.is_empty() && (prev_lower || next_lower) {
            words.push(humanize_setting_word(&cur));
            cur.clear();
        }
        cur.push(ch);
    }
    if !cur.is_empty() {
        words.push(humanize_setting_word(&cur));
    }
    words
}

pub(super) fn fallback_setting_title(key: &str) -> String {
    let parts: Vec<&str> = key.split('.').filter(|s| !s.is_empty()).collect();
    if parts.is_empty() {
        return String::new();
    }
    let category = split_identifier_words(parts[0]).join(" ");
    if parts.len() == 1 {
        return category;
    }
    let rest_slice = if parts[0] == "grammar" && parts.len() >= 3 && parts[1] == "group" {
        &parts[2..]
    } else {
        &parts[1..]
    };
    let rest: Vec<String> = rest_slice
        .iter()
        .flat_map(|seg| split_identifier_words(seg))
        .collect();
    if rest.is_empty() {
        category
    } else {
        format!("{category}: {}", rest.join(" "))
    }
}

impl SettingsPort<'_, '_> {
    fn infos(
        &self,
        definitions: impl Iterator<Item = &'static SettingDefinition>,
    ) -> Vec<SettingInfo> {
        self.cx.read(|cx| {
            let Some(settings) = cx.try_global::<SettingsHandle>() else {
                return Vec::new();
            };
            let hub = settings.0.read(cx).hub();
            with_i18n(cx, |i18n| {
                definitions
                    .map(|def| {
                        let label =
                            with_numbered_places(&catalogue_label(def.id, &|ftl| i18n.get(ftl)));
                        let title = if label.is_empty() {
                            fallback_setting_title(def.id)
                        } else {
                            label
                        };
                        SettingInfo {
                            key: def.id.to_owned(),
                            title,
                            value: setting_value_to_json(&hub.value(def, WindowId::YOURS)),
                            default_value: setting_value_to_json(&def.default.to_value()),
                            setting_type: setting_type_name(def.setting_type).to_owned(),
                            scope: def.scope.name().to_owned(),
                            source: APP_SETTINGS.to_owned(),
                            projectable: def.projectable(),
                            secret: false,
                            user_only: def.guard().is_some(),
                        }
                    })
                    .collect()
            })
        })
    }
}

impl SettingsHost for SettingsPort<'_, '_> {
    fn list(&self) -> Vec<SettingInfo> {
        self.infos(SETTING_DEFINITIONS.iter().filter(|def| is_offered(def)))
    }

    fn find(&self, key: &str) -> Option<SettingInfo> {
        self.infos(offered_setting(key).into_iter()).pop()
    }

    fn set(&mut self, key: &str, value: &Value) -> Result<(), SettingRefusal> {
        let def = offered_setting(key).ok_or(SettingRefusal::Refused)?;
        let value =
            json_to_setting_value(def.setting_type, value).ok_or(SettingRefusal::Refused)?;
        self.cx.update(|cx| {
            let settings = cx
                .try_global::<SettingsHandle>()
                .map(|handle| handle.0.clone())
                .ok_or(SettingRefusal::Refused)?;
            settings
                .update(cx, |settings, cx| settings.set(def.id, value, cx))
                .map_err(|_| SettingRefusal::Refused)
        })
    }

    fn open(&mut self, setting: &str, project: bool) {
        let args = if setting.is_empty() {
            if project {
                json!({ "link": "hikarisub://settings?scope=project" })
            } else {
                Value::Null
            }
        } else if project {
            json!({ "link": format!("hikarisub://settings/{setting}?scope=project") })
        } else {
            json!({ "link": format!("hikarisub://settings/{setting}") })
        };
        self.after.borrow_mut().push(Box::new(move |cx| {
            dispatch_in_main_window("GLOBAL_SETTINGS", args, cx);
        }));
    }
}
