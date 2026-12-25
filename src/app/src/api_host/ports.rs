use std::cell::RefCell;
use std::collections::HashMap;
use std::env;
use std::fs::{self, File};
use std::io::{self, Read as _};
use std::path::{Path, PathBuf};
use std::sync::Arc;

use gpui::App;
use hikari_ai::review_controller::ReviewController;
use hikari_api::{
    APP_SETTINGS, AiReviewHost, AppPlaces, DocumentHost, FileHost, FontHost, NODE_GRAPH_FOLDER,
    PresenceHost, ProjectHost, ProjectList, ProjectState, SettingInfo, SettingRefusal,
    SettingsHost, StagedFile, TranslationHost, WorkspaceDocument,
};
use hikari_document::{
    ContentId, DocumentId, DocumentSession, Selection, SubtitleDocument, atomic_write,
};
use hikari_fonts::FontServicePort;
use hikari_hss_session::GeneratedView;
use hikari_i18n::FluentArgs;
use hikari_plugin_protocol::registry::{Source, load_registry};
use hikari_settings::{
    SETTING_DEFINITIONS, SettingDefinition, SettingDisposition, SettingType, SettingValue,
    SettingsStorage as _, UNREAD_SETTINGS, UserFolder, UserFolderEnv, WindowId, catalogue_label,
    find_setting, ids, load_project_file,
};
use hikari_shell::{
    OpenProject, ProjectsHandle, SettingsHandle, active_project, document_project,
    document_settings_window,
};
use hikari_tools::translation_project::honya_folder_for_document;
use hikari_vcs_panel::source_control::UNREADABLE_SETTINGS;
use serde_json::{Value, json};

use super::commands::dispatch_in_main_window;
use super::{AfterCallQueue, AppApi, with_i18n};
use crate::AUTOMATION_INCLUDE_ENV;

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
    let file = File::open(path).ok()?;
    let mut buf = Vec::new();
    file.take(limit as u64).read_to_end(&mut buf).ok()?;
    Some(buf)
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
                    .map(|def| SettingInfo {
                        key: def.id.to_owned(),
                        title: with_numbered_places(&catalogue_label(def.id, &|ftl| i18n.get(ftl))),
                        value: setting_value_to_json(&hub.value(def, WindowId::YOURS)),
                        default_value: setting_value_to_json(&def.default.to_value()),
                        setting_type: setting_type_name(def.setting_type).to_owned(),
                        scope: def.scope.name().to_owned(),
                        source: APP_SETTINGS.to_owned(),
                        projectable: def.projectable(),
                        secret: false,
                        user_only: def.guard().is_some(),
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
