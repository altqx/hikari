mod automation;
mod commands;
mod effects;
mod grid;
mod karaoke;
mod media;
mod packages;
mod panels;
mod plugin_calls;
mod plugin_git;
mod plugins;
mod ports;
mod slow;
#[cfg(test)]
mod tests;

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::rc::Rc;
use std::sync::{Arc, mpsc};
use std::thread::{self, ThreadId};
use std::time::{Duration, Instant};

use futures::StreamExt as _;
use futures::channel::mpsc as async_mpsc;
use gpui::{App, AsyncApp, Entity, Global, Subscription};
use hikari_ai::agent_controller::AgentController;
use hikari_ai::{AiApiHost, ApiCaller, ApiError, ApiReply, SettledCall, StillWaiting, api_errors};
use hikari_ai_ui::review::AiReviewHub;
use hikari_api::folder_skills::{SkillHost, SkillTiers};
use hikari_api::{
    AiReviewHost, Api, ApiError as HikariApiError, ApiHost, ApiResult, AskedGit, AutomationHost,
    Caller, CommandHost, DocumentHost, EventBus, FROZEN_REFERENCE_JSON, GitHost, PanelHost,
    PresenceHost, Problems, ProgramHost, Registry, ReloadDocumentOutcome, RowMarks, SettingsHost,
    TemplatePreviewOutcome, VcsFailure, VideoFrameData, WorkspaceDocument, asked_git,
    check_write_place, git_failure,
};
use hikari_automation::KaraokePreviewRunner;
use hikari_automation_ui::AutomationRuntimeHandle;
use hikari_document::{DocumentId, SessionGenerations};
use hikari_i18n::I18n;
use hikari_plugins_ui::command_facts;
use hikari_settings::UserFolderEnv;
use hikari_shell::{
    DocumentSessionChanged, DocumentSessionEntity, I18nHandle, MediaSessionChanged,
    MediaSessionHandle, ProjectChanged, ProjectsHandle, ServiceRegistryGlobal, SettingsHandle,
    WorkspaceChanged, WorkspaceEntity, WorkspaceHandle, current_generated_lines, lua_trust,
};
use hikari_spelling_ui::GrammarAnswer;
use hikari_tools_ui::{SharedProblemsChanged, shared_problems};
use hikari_vcs::GitEngine;
use hikari_vcs_panel::source_control::{SourceControlHandle, do_thread_work, settle_thread_work};
use hikari_video::frame::VideoDecoderFactory;
use serde_json::Value;

use crate::audio_wiring::shown_audio_peaks;
use crate::automation_plugins::formats::file_format;
use crate::media_commands::open_audio_path;
use crate::video_source::LiveVideoFrameSource;
use crate::video_wiring::live_video;
use automation::{AutomationPort, watch_macros};
use commands::{CommandsPort, RanCommands, watch_commands};
use effects::EffectsPort;
use grid::ShownInGrid;
use karaoke::{AlignPort, HssTemplatePort, KaraokePort, loaded_templater_script};
use media::{
    GeneratedInPicture, KeyframesPort, MediaMuxPort, MediaPort, OpenVideo, RenderPort, Shown,
};
use packages::PackageDesk;
pub(crate) use packages::{call_about_package, is_about_package};
use panels::{PanelsPort, watch_panels};
pub(crate) use plugin_calls::{
    PluginAnswer, call_for_plugin, clear_marks_of_caller, end_open_group, forget_caller,
    marks_of_caller, subscribe_caller, tell_repository_changed,
};
pub(crate) use plugin_git::call_slowly;
use plugins::PluginsPort;
pub(crate) use ports::project_list;
use ports::{
    AppCell, DocumentsPort, FilesPort, FontsPort, GrammarPort, MotionPort, PresencePort,
    ProjectPort, ReviewPort, SettingsPort, SpellingPort, TranslationPort, WorkspacePort,
};
use slow::{Done, SlowWork, Studio, Wanted};

fn with_i18n<R>(cx: &App, f: impl FnOnce(&I18n) -> R) -> R {
    match cx.try_global::<I18nHandle>() {
        Some(handle) => f(handle.0.read(cx).runtime()),
        None => f(&I18n::bundled()),
    }
}

type AfterCallAction = Box<dyn FnOnce(&mut App)>;
type AfterCallQueue = Rc<RefCell<Vec<AfterCallAction>>>;

/// What an API call works on; held by the call while it runs.
struct ApiState {
    api: Api,
    skills: Option<SkillTiers>,
    marks: RowMarks,
}

pub(crate) struct AppApi {
    user_folder: Option<PathBuf>,
    folders: UserFolderEnv,
    state: Option<ApiState>,
    events: EventBus,
    ran: RanCommands,
    studio: Option<Rc<Studio>>,
    in_grid: ShownInGrid,
    subscriptions: Vec<Subscription>,
    panels_sub: Option<Subscription>,
    macros_sub: Option<Subscription>,
    session_subs: HashMap<DocumentId, Subscription>,
}

impl Global for AppApi {}

impl AppApi {
    fn new(user_folder: Option<&Path>) -> Self {
        let skills = user_folder
            .filter(|folder| !folder.as_os_str().is_empty())
            .map(|folder| SkillTiers::new(folder.join("ai").join("skills")));
        let api = Api::new();
        Self {
            events: api.event_bus(),
            state: Some(ApiState {
                api,
                skills,
                marks: RowMarks::new(),
            }),
            user_folder: user_folder.map(Path::to_path_buf),
            folders: UserFolderEnv::current(),
            ran: RanCommands::default(),
            studio: None,
            in_grid: ShownInGrid::default(),
            subscriptions: Vec::new(),
            panels_sub: None,
            macros_sub: None,
            session_subs: HashMap::new(),
        }
    }
}

fn is_api_busy(cx: &App) -> bool {
    cx.try_global::<AppApi>()
        .is_none_or(|app_api| app_api.state.is_none())
}

/// The Git that Source control uses, without the trust that it gives folders.
fn chosen_git(cx: &App) -> GitEngine {
    let source_control = cx.try_global::<SourceControlHandle>();
    source_control.map_or_else(GitEngine::new, |it| it.0.read(cx).untrusted_git())
}

struct GitPort<'a>(&'a RefCell<SlowWork>);

impl GitHost for GitPort<'_> {
    fn work(&mut self, asked: AskedGit) -> Option<Result<Value, VcsFailure>> {
        match self.0.borrow_mut().ask(Wanted::Git(Box::new(asked)))? {
            Done::Git(done) => Some(done),
            _ => None,
        }
    }
}

struct TakenSession {
    id: DocumentId,
    entity: Entity<DocumentSessionEntity>,
    before: SessionGenerations,
}

struct OpenDocuments {
    port: DocumentsPort,
    taken: Vec<TakenSession>,
    paths: HashMap<DocumentId, PathBuf>,
}

fn take_documents(cx: &mut App) -> Option<OpenDocuments> {
    let workspace = cx.try_global::<WorkspaceHandle>()?.0.clone();
    let untitled = with_i18n(cx, |i18n| i18n.get("documents-untitled").into_owned());
    let ws = workspace.read(cx);
    let editing_target = ws.active_document();
    let reference = ws.reference();
    let open: Vec<_> = ws
        .documents()
        .into_iter()
        .filter_map(|id| {
            let path = ws.destination(id).map(Path::to_path_buf);
            Some((id, ws.session_entity(id)?, path))
        })
        .collect();

    let mut documents = Vec::with_capacity(open.len());
    let mut sessions = HashMap::with_capacity(open.len());
    let mut taken = Vec::with_capacity(open.len());
    let mut paths = HashMap::new();
    let mut generated = HashMap::new();
    for (id, entity, path) in open {
        if let Some(view) = hikari_shell::generated_lines(id, cx) {
            let is_current = current_generated_lines(id, cx).is_some();
            let revision = entity.read(cx).session().revision();
            generated.insert(id, (is_current.then_some(revision), view));
        }
        let title = path
            .as_deref()
            .and_then(Path::file_name)
            .map_or_else(|| untitled.clone(), |name| name.to_string_lossy().into());
        documents.push(WorkspaceDocument {
            id,
            title,
            path: path.as_ref().map(|path| path.to_string_lossy().into()),
            plugin_format: path.as_deref().and_then(|path| file_format(path, cx)),
        });
        if let Some(path) = path {
            paths.insert(id, path);
        }
        let (session, before) = entity.update(cx, |doc, _| doc.take_session());
        sessions.insert(id, session);
        taken.push(TakenSession { id, entity, before });
    }
    Some(OpenDocuments {
        port: DocumentsPort {
            documents,
            editing_target,
            reference,
            sessions,
            generated,
        },
        taken,
        paths,
    })
}

fn return_documents(open: OpenDocuments, cx: &mut App) {
    let mut sessions = open.port.sessions;
    for TakenSession { id, entity, before } in open.taken {
        if let Some(session) = sessions.remove(&id) {
            entity.update(cx, |doc, cx| doc.return_session(session, before, cx));
        }
    }
}

/// What only some calls reach.
#[derive(Default)]
struct PluginReach<'a> {
    programs: Option<&'a mut dyn ProgramHost>,
    problems: Option<&'a mut Problems>,
    packages: Option<&'a mut PackageDesk>,
    slow: Option<&'a RefCell<SlowWork>>,
}

pub(crate) fn with_api_host<R>(cx: &mut App, f: impl FnOnce(&mut Api, &mut ApiHost<'_>) -> R) -> R {
    with_plugin_reach(cx, PluginReach::default(), f)
}

fn with_plugin_reach<R>(
    cx: &mut App,
    reach: PluginReach<'_>,
    f: impl FnOnce(&mut Api, &mut ApiHost<'_>) -> R,
) -> R {
    let no_slow_work = RefCell::default();
    let slow = reach.slow.unwrap_or(&no_slow_work);
    let ApiState {
        mut api,
        skills,
        mut marks,
    } = cx
        .global_mut::<AppApi>()
        .state
        .take()
        .expect("AppApi cannot be entered recursively");
    let after = AfterCallQueue::default();
    let command_facts = command_facts(cx);
    let store = shared_problems(cx);
    let mut problems = store.update(cx, |store, _| store.take());
    let mut open = take_documents(cx);
    let open_ids: Option<Vec<DocumentId>> = open
        .as_ref()
        .map(|open| open.port.documents.iter().map(|doc| doc.id).collect());
    let paths = open
        .as_mut()
        .map(|open| std::mem::take(&mut open.paths))
        .unwrap_or_default();
    let mut review_port = AiReviewHub::global(cx).map(|hub| ReviewPort {
        controller: Arc::clone(hub.read(cx).controller()),
    });
    let services = cx
        .try_global::<ServiceRegistryGlobal>()
        .map(|services| services.0.clone());
    let video = live_video(cx).and_then(|live| OpenVideo::of(&live));
    let video_resolution = video.as_ref().map(OpenVideo::resolution);
    let audio = shown_audio_peaks(cx);
    let shown = open.as_ref().and_then(|open| {
        let id = open.port.editing_target?;
        Some(Shown {
            document: open.port.sessions.get(&id)?.document().clone(),
            generated: GeneratedInPicture::of(id, cx),
        })
    });
    let generated = open_ids.iter().flatten();
    let generated = generated.filter_map(|&id| Some((id, GeneratedInPicture::of(id, cx)?)));
    let generated = generated.collect();
    let clips_dir = cx
        .global::<AppApi>()
        .user_folder
        .as_ref()
        .filter(|folder| !folder.as_os_str().is_empty())
        .map(|folder| folder.join("ai").join("clips"));
    let font_service = cx
        .try_global::<hikari_fonts_ui::FontServiceGlobal>()
        .map(|service| Arc::clone(&service.0));
    let mut media_port = MediaPort::new(
        video.clone(),
        audio.clone(),
        open_audio_path(cx),
        shown,
        slow,
    );
    let mut media_mux_port = MediaMuxPort {
        video: video.clone(),
        clips_dir,
        font_service,
        slow,
    };
    let mut render_port = RenderPort {
        video,
        fallback_renderer: services
            .as_ref()
            .map(|services| Arc::clone(services.subtitle_renderer())),
        generated,
        slow,
    };
    let audio_display = audio.as_ref().and_then(|audio| audio.audio());
    let templater_script = loaded_templater_script(cx);
    let mut karaoke_port = KaraokePort::new(
        services
            .as_ref()
            .map(|services| Arc::clone(services.morph_analyzer()))
            .filter(|analyzer| analyzer.is_available()),
        audio_display.clone(),
        lua_trust(cx),
        templater_script,
        slow,
    );
    let mut align_port = AlignPort::new(audio_display, slow);
    let fonts = cx
        .try_global::<MediaSessionHandle>()
        .map(|media| media.0.read(cx).font_environment().clone())
        .unwrap_or_default();
    let font_service = cx
        .try_global::<hikari_fonts_ui::FontServiceGlobal>()
        .map(|global| Arc::clone(&global.0));
    let effects_port = EffectsPort::new(services, audio, video_resolution, fonts);
    let has_settings = cx.has_global::<SettingsHandle>();
    let has_automation = cx.has_global::<AutomationRuntimeHandle>();
    let has_presence = crate::presence::is_installed(cx);
    let git = chosen_git(cx);

    let out = {
        let cx_cell = RefCell::new(&mut *cx);
        let app = AppCell::new(&cx_cell);
        let mut files_port = FilesPort(app);
        let fonts_port = FontsPort {
            cx: app,
            service: font_service,
        };
        let spelling_port = SpellingPort { cx: app };
        let mut grammar_port = GrammarPort { cx: app, slow };
        let motion_port = MotionPort { cx: app };
        let mut presence_port = has_presence.then_some(PresencePort(app));
        let project_port = ProjectPort(app);
        let mut workspace_port = WorkspacePort {
            cx: app,
            after: Rc::clone(&after),
            slow,
        };
        let mut hss_templates_port = HssTemplatePort { cx: app, slow };
        let translation_port = TranslationPort { cx: app, paths };
        let mut keyframes_port = KeyframesPort(app);
        let mut git_port = GitPort(slow);
        let mut commands_port = CommandsPort {
            cx: app,
            after: Rc::clone(&after),
            events: api.event_bus(),
        };
        let mut plugins_port = PluginsPort {
            cx: app,
            after: Rc::clone(&after),
            facts: command_facts,
            packages: reach.packages,
        };
        let mut automation_port = has_automation.then_some(AutomationPort { cx: app, slow });
        let mut panels_port = PanelsPort::new(app, Rc::clone(&after));
        let mut settings_port = has_settings.then(|| SettingsPort {
            cx: app,
            after: Rc::clone(&after),
        });
        let mut host = ApiHost {
            documents: open
                .as_mut()
                .map(|open| &mut open.port as &mut dyn DocumentHost),
            automation: automation_port
                .as_mut()
                .map(|port| port as &mut dyn AutomationHost),
            commands: Some(&mut commands_port as &mut dyn CommandHost),
            panels: Some(&mut panels_port as &mut dyn PanelHost),
            settings: settings_port
                .as_mut()
                .map(|port| port as &mut dyn SettingsHost),
            files: Some(&mut files_port),
            plugins: Some(&mut plugins_port),
            review: review_port
                .as_mut()
                .map(|port| port as &mut dyn AiReviewHost),
            skills: skills.as_ref().map(|skills| skills as &dyn SkillHost),
            presence: presence_port
                .as_mut()
                .map(|port| port as &mut dyn PresenceHost),
            project: Some(&project_port),
            workspace: Some(&mut workspace_port),
            translation: Some(&translation_port),
            problems: Some(match reach.problems {
                Some(own) => own,
                None => &mut problems,
            }),
            programs: reach.programs.map(|port| port as &mut dyn ProgramHost),
            marks: Some(&mut marks),
            regex: effects_port
                .services
                .as_ref()
                .map(|services| services.regex_engine().as_ref()),
            media: Some(&mut media_port),
            media_mux: Some(&mut media_mux_port),
            render: Some(&mut render_port),
            keyframes: Some(&mut keyframes_port),
            align: Some(&mut align_port),
            karaoke: Some(&mut karaoke_port),
            hss_templates: Some(&mut hss_templates_port),
            effects: Some(&effects_port),
            typeset: Some(&effects_port),
            motion: Some(&motion_port),
            fonts: Some(&fonts_port),
            spelling: Some(&spelling_port),
            grammar: Some(&mut grammar_port),
            morph: effects_port
                .services
                .as_ref()
                .map(|services| services.morph_analyzer().as_ref()),
            vcs: Some(&git),
            git: Some(&mut git_port),
            ..ApiHost::default()
        };
        let out = f(&mut api, &mut host);
        api.observe(&mut host);
        out
    };

    if let Some(open_ids) = open_ids {
        marks.keep_only(&open_ids);
        let open_ids: Vec<u64> = open_ids.into_iter().map(|id| id.0).collect();
        problems.keep_only(&open_ids);
    }
    if let Some(open) = open {
        return_documents(open, cx);
    }
    let marked = marks.take_changed();
    cx.global_mut::<AppApi>().state = Some(ApiState { api, skills, marks });
    store.update(cx, |store, cx| store.give_back(problems, cx));
    grid::follow(&marked, cx);

    for action in after.take() {
        action(cx);
    }
    out
}

/// Announces what changed since the last API call, unless a call is running and will do so.
fn observe_changes(cx: &mut App) {
    if !is_api_busy(cx) {
        with_api_host(cx, |_, _| ());
    }
}

enum Job {
    Call {
        caller: Caller,
        operation: String,
        params: Value,
        waiting: StillWaiting,
        reply: ApiReply,
    },
    WriteTarget {
        caller: Caller,
        params: Value,
        reply: mpsc::SyncSender<Option<String>>,
    },
    HoldsCodeOrSettings {
        path: String,
        reply: mpsc::SyncSender<bool>,
    },
    Settle {
        caller: Caller,
        operation: String,
        params: Value,
        reply: mpsc::SyncSender<Result<SettledCall, ApiError>>,
    },
}

fn to_api_caller(caller: &ApiCaller) -> Caller {
    Caller {
        id: caller.id.clone(),
        label: caller.label.clone(),
        all_documents: caller.all_documents,
        attached: caller.attached.iter().copied().map(DocumentId).collect(),
        reviewed: caller.reviewed,
        skills: caller.skills,
        project: caller.project.clone().unwrap_or_default(),
        script_approved: caller.script_approved,
        approved_package: caller.approved_package.clone().unwrap_or_default(),
        ..Caller::default()
    }
}

fn map_error(err: HikariApiError) -> ApiError {
    let data = match err.data {
        Value::Null => None,
        other => Some(other),
    };
    ApiError {
        code: err.code,
        message: err.message,
        data,
    }
}

fn unavailable_error() -> ApiError {
    ApiError::new(api_errors::UNAVAILABLE, "Hikari's API isn't available")
}

type Answer = Box<dyn FnOnce() + Send>;

struct AppAiApiHost {
    sender: async_mpsc::UnboundedSender<Job>,
    /// Gives submitted calls their results: writing a large one to the sidecar can take a while.
    answers: mpsc::Sender<Answer>,
    ui_thread: ThreadId,
}

impl AppAiApiHost {
    fn on_ui_thread(&self) -> bool {
        thread::current().id() == self.ui_thread
    }

    fn queue_call(
        &self,
        caller: &ApiCaller,
        method: &str,
        params: Value,
        waiting: StillWaiting,
        reply: ApiReply,
    ) {
        let job = Job::Call {
            caller: to_api_caller(caller),
            operation: method.to_owned(),
            params,
            waiting,
            reply,
        };
        if let Err(unsent) = self.sender.unbounded_send(job)
            && let Job::Call { reply, .. } = unsent.into_inner()
        {
            reply(Err(unavailable_error()));
        }
    }
}

impl AiApiHost for AppAiApiHost {
    fn call(&self, caller: &ApiCaller, method: &str, params: Value) -> Result<Value, ApiError> {
        if self.on_ui_thread() {
            return Err(unavailable_error());
        }
        let (tx, rx) = mpsc::sync_channel(1);
        let reply = Box::new(move |result| {
            let _ = tx.send(result);
        });
        self.queue_call(caller, method, params, Arc::new(|| true), reply);
        rx.recv().unwrap_or_else(|_| Err(unavailable_error()))
    }

    fn submit(&self, caller: &ApiCaller, method: &str, params: Value, done: ApiReply) {
        self.submit_while(caller, method, params, Arc::new(|| true), done);
    }

    fn submit_while(
        &self,
        caller: &ApiCaller,
        method: &str,
        params: Value,
        waiting: StillWaiting,
        done: ApiReply,
    ) {
        let answers = self.answers.clone();
        let reply = Box::new(move |result| {
            let _ = answers.send(Box::new(move || done(result)));
        });
        self.queue_call(caller, method, params, waiting, reply);
    }

    fn write_target(&self, caller: &ApiCaller, params: &Value) -> Option<String> {
        if self.on_ui_thread() {
            return None;
        }
        let (tx, rx) = mpsc::sync_channel(1);
        let job = Job::WriteTarget {
            caller: to_api_caller(caller),
            params: params.clone(),
            reply: tx,
        };
        if self.sender.unbounded_send(job).is_err() {
            return None;
        }
        rx.recv().ok().flatten()
    }

    fn holds_code_or_settings(&self, path: &str) -> bool {
        if self.on_ui_thread() {
            return true;
        }
        let (reply, answer) = mpsc::sync_channel(1);
        let path = path.to_owned();
        self.sender
            .unbounded_send(Job::HoldsCodeOrSettings { path, reply })
            .is_err()
            || answer.recv().unwrap_or(true)
    }

    fn settle(
        &self,
        caller: &ApiCaller,
        operation: &str,
        params: &Value,
    ) -> Result<Option<SettledCall>, ApiError> {
        let gone = || ApiError::new(api_errors::UNAVAILABLE, "Git can't be asked now.");
        if self.on_ui_thread() {
            return Err(gone());
        }
        let (reply, answer) = mpsc::sync_channel(1);
        let job = Job::Settle {
            caller: to_api_caller(caller),
            operation: operation.to_owned(),
            params: params.clone(),
            reply,
        };
        self.sender.unbounded_send(job).map_err(|_| gone())?;
        answer.recv().map_err(|_| gone())?.map(Some)
    }

    fn operation_summary(&self, method: &str) -> Option<String> {
        Registry::global().find(method).map(|op| op.summary.clone())
    }

    fn api_reference(&self) -> Value {
        serde_json::from_str(FROZEN_REFERENCE_JSON)
            .expect("embedded reference-v1.json must be valid JSON")
    }
}

fn watch_sessions(workspace: &Entity<WorkspaceEntity>, cx: &mut App) {
    let ws = workspace.read(cx);
    let open: Vec<_> = ws
        .open_documents()
        .iter()
        .filter_map(|&id| ws.session_entity(id).map(|entity| (id, entity)))
        .collect();
    let mut subs = std::mem::take(&mut cx.global_mut::<AppApi>().session_subs);
    subs.retain(|id, _| open.iter().any(|(open, _)| open == id));
    for (id, entity) in open {
        subs.entry(id).or_insert_with(|| {
            cx.subscribe(&entity, |_, event: &DocumentSessionChanged, cx| {
                if event.diff.document || event.diff.selection {
                    observe_changes(cx);
                }
            })
        });
    }
    cx.global_mut::<AppApi>().session_subs = subs;
}

fn announce_saved(workspace: &Entity<WorkspaceEntity>, document: DocumentId, cx: &mut App) {
    let ws = workspace.read(cx);
    let target = ws.active_document();
    let Some(path) = ws.destination(document) else {
        return;
    };
    let Some(session) = ws.session_entity(document) else {
        return;
    };
    let path = path.to_string_lossy().into_owned();
    let revision = session.read(cx).session().revision();
    if let Some(state) = &mut cx.global_mut::<AppApi>().state {
        state.api.document_saved(target, document, &path, revision);
    }
}

fn watch_app(cx: &mut App) {
    let mut subs = Vec::new();
    if let Some(workspace) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) {
        subs.push(
            cx.subscribe(&workspace, |ws, change: &WorkspaceChanged, cx| {
                watch_sessions(&ws, cx);
                observe_changes(cx);
                close_other_videos(cx);
                if let WorkspaceChanged::Saved(document) = change {
                    announce_saved(&ws, *document, cx);
                }
            }),
        );
        watch_sessions(&workspace, cx);
    }
    if let Some(projects) = cx.try_global::<ProjectsHandle>().map(|h| h.0.clone()) {
        subs.push(cx.subscribe(&projects, |_, _: &ProjectChanged, cx| observe_changes(cx)));
    }
    if let Some(media) = cx.try_global::<MediaSessionHandle>().map(|h| h.0.clone()) {
        subs.push(cx.subscribe(&media, |_, change: &MediaSessionChanged, cx| {
            if change.timeline_changed {
                close_other_videos(cx);
            }
        }));
    }
    let store = shared_problems(cx);
    subs.push(
        cx.subscribe(&store, |_, change: &SharedProblemsChanged, cx| {
            let target = active_document(cx);
            if let Some(state) = &mut cx.global_mut::<AppApi>().state {
                state
                    .api
                    .problems_changed(target, change.document, &change.sources);
            }
            grid::follow(&[change.document], cx);
        }),
    );
    cx.global_mut::<AppApi>().subscriptions = subs;
    watch_commands(cx);
    watch_panels(cx);
    watch_macros(cx);
}

fn active_document(cx: &App) -> Option<DocumentId> {
    cx.try_global::<WorkspaceHandle>()?
        .0
        .read(cx)
        .active_document()
}

fn holds_code_or_settings(path: &str, cx: &mut App) -> bool {
    with_api_host(cx, |_, host| {
        check_write_place(host, &Caller::default(), path, path).is_err()
    })
}

async fn settle(
    caller: &Caller,
    operation: &str,
    mut params: Value,
    cx: &mut AsyncApp,
) -> Result<SettledCall, Box<HikariApiError>> {
    let registry = Registry::global();
    if let Some(op) = registry.find(operation) {
        registry.check_params(op, &params)?;
    }
    let asked =
        cx.update(|cx| with_api_host(cx, |_, host| asked_git(host, caller, operation, &params)))?;
    let settled = settle_thread_work(asked, cx).await.map_err(git_failure)?;
    if let Some(params) = params.as_object_mut() {
        params.extend(settled.params);
    }
    let about = settled.about.into_iter();
    Ok(SettledCall {
        params,
        must_ask: settled.must_ask,
        about: about.map(|it| (it.what.to_owned(), it.text)).collect(),
    })
}

/// `typeset.apply` draws each of its up to 100 Lines in a step of its own.
const MOST_SLOW_STEPS: usize = 128;

/// Runs an operation, first getting what it waits for.
pub(crate) async fn call_api(
    caller: &Caller,
    operation: &str,
    params: &Value,
    waiting: &StillWaiting,
    cx: &mut AsyncApp,
) -> ApiResult {
    let slow = RefCell::new(SlowWork::default());
    let call = |cx: &mut AsyncApp| {
        let result = cx.update(|cx| {
            let reach = PluginReach {
                slow: Some(&slow),
                ..PluginReach::default()
            };
            with_plugin_reach(cx, reach, |api, host| {
                api.call(host, caller, operation, params)
            })
        });
        (result, slow.borrow_mut().take_missing())
    };
    let (mut result, mut missing) = call(cx);
    for _ in 0..MOST_SLOW_STEPS {
        let Some(wanted) = missing.filter(|_| waiting()) else {
            break;
        };
        let Some(done) = do_wanted(wanted.clone(), waiting, cx).await else {
            break;
        };
        slow.borrow_mut().give(wanted, done);
        (result, missing) = call(cx);
    }
    result
}

async fn do_wanted(wanted: Wanted, waiting: &StillWaiting, cx: &mut AsyncApp) -> Option<Done> {
    match wanted {
        Wanted::Macro { request, wait } => {
            Some(Done::Macro(automation::run_macro(request, wait, cx).await))
        }
        Wanted::Git(asked) => Some(Done::Git(do_thread_work(*asked, waiting.clone(), cx).await)),
        Wanted::Script(script) => Some(Done::Script(automation::run_script(script, cx).await)),
        Wanted::Grammar { texts, backend } => {
            let mut results = Vec::with_capacity(texts.len());
            for text in texts {
                if !waiting() {
                    return None;
                }
                if text.trim().is_empty() {
                    results.push(Vec::new());
                    continue;
                }
                match backend.check(&text).await {
                    GrammarAnswer::Found(findings) => results.push(findings),
                    GrammarAnswer::Stopped(reason) => {
                        return Some(Done::Grammar(Err(reason)));
                    }
                    GrammarAnswer::Dropped => {
                        return Some(Done::Grammar(Err(
                            "Grammar checker dropped the request.".to_owned()
                        )));
                    }
                }
            }
            Some(Done::Grammar(Ok(results)))
        }
        Wanted::ReloadDocument { document, force } => {
            let outcome = cx.update(|cx| {
                let res = if force {
                    crate::file_bars::force_reload_document_from_disk(document, cx)
                } else {
                    crate::file_bars::reload_document_from_disk(document, cx)
                };
                match res {
                    Ok(crate::file_bars::ReloadOutcome::Reloaded {
                        document,
                        revision,
                        lines,
                    }) => ReloadDocumentOutcome::Reloaded {
                        document,
                        revision,
                        lines,
                    },
                    Ok(crate::file_bars::ReloadOutcome::Unchanged { document, revision }) => {
                        ReloadDocumentOutcome::Unchanged { document, revision }
                    }
                    Err(crate::file_bars::ReloadFailure::Dirty) => ReloadDocumentOutcome::Dirty,
                    Err(crate::file_bars::ReloadFailure::PendingReview) => {
                        ReloadDocumentOutcome::PendingReview
                    }
                    Err(crate::file_bars::ReloadFailure::NoFileOnDisk) => {
                        ReloadDocumentOutcome::NoFileOnDisk
                    }
                    Err(crate::file_bars::ReloadFailure::Saving) => ReloadDocumentOutcome::Saving,
                    Err(crate::file_bars::ReloadFailure::TooLarge) => {
                        ReloadDocumentOutcome::TooLarge
                    }
                    Err(crate::file_bars::ReloadFailure::UnsupportedFormat) => {
                        ReloadDocumentOutcome::UnsupportedFormat
                    }
                    Err(crate::file_bars::ReloadFailure::UnknownDocument) => {
                        ReloadDocumentOutcome::NotFound
                    }
                    Err(other) => ReloadDocumentOutcome::Failed(format!(
                        "Could not reload document from disk ({}).",
                        other.code()
                    )),
                }
            });
            Some(Done::ReloadDocument(outcome))
        }
        Wanted::KaraokeTemplatePreview { script, snapshot } => {
            let helper = crate::template_helper();
            let (tx, mut rx) = futures::channel::oneshot::channel();
            let runner = cx.update(|cx| {
                let runner = KaraokePreviewRunner::new(helper.path, helper.include);
                let services = cx.try_global::<ServiceRegistryGlobal>();
                let measure = hikari_automation::measure_service_handler(
                    services.map(|s| Arc::clone(s.text_measure())),
                    services.map(|s| Arc::clone(s.glyph_outlines())),
                );
                let window = hikari_shell::active_settings_window(cx);
                let runtime = cx.try_global::<AutomationRuntimeHandle>();
                runner.set_service_handler(match runtime {
                    Some(runtime) => runtime.0.read(cx).templater_services(measure, window, cx),
                    None => measure,
                });
                runner.set_script(script);
                runner
            });
            runner.run(
                *snapshot,
                Box::new(move |preview| {
                    let _ = tx.send(TemplatePreviewOutcome {
                        result: preview.result,
                        error: preview.error,
                    });
                }),
            );
            let deadline = Instant::now() + hikari_hss_generate::DEFAULT_LUA_TIMEOUT;
            let outcome = loop {
                match rx.try_recv() {
                    Ok(Some(outcome)) => break Some(outcome),
                    Err(_) => {
                        break Some(TemplatePreviewOutcome {
                            result: None,
                            error: "cancelled".to_owned(),
                        });
                    }
                    Ok(None) => {}
                }
                if !waiting() {
                    runner.cancel();
                    break None;
                }
                if Instant::now() >= deadline {
                    runner.cancel();
                    break Some(TemplatePreviewOutcome {
                        result: None,
                        error: "timeout".to_owned(),
                    });
                }
                cx.background_executor()
                    .timer(Duration::from_millis(25))
                    .await;
            };
            drop(runner);
            outcome.map(Done::KaraokeTemplatePreview)
        }
        wanted => {
            let done = cx.update(studio)?.run(wanted, waiting).await.ok()?;
            waiting().then_some(done)
        }
    }
}

fn studio(cx: &mut App) -> Option<Rc<Studio>> {
    if let Some(studio) = &cx.try_global::<AppApi>()?.studio {
        return Some(Rc::clone(studio));
    }
    let decoders = cx.try_global::<ApiVideoDecoders>()?.0.clone();
    let studio = Rc::new(Studio::start(decoders).ok()?);
    cx.global_mut::<AppApi>().studio = Some(Rc::clone(&studio));
    let at_quit = Rc::clone(&studio);
    cx.on_app_quit(move |_| {
        at_quit.end_aligners();
        async {}
    })
    .detach();
    Some(studio)
}

/// Reads one frame of `live` off the UI thread, with `script` drawn on it if given.
pub(crate) fn read_picture(
    live: &Arc<LiveVideoFrameSource>,
    frame: u64,
    script: Option<Vec<u8>>,
    cx: &mut App,
) -> impl Future<Output = Option<VideoFrameData>> + use<> {
    let work = OpenVideo::of(live).map(|video| Wanted::Video(video.picture(frame, script)));
    let waiting: StillWaiting = Arc::new(|| true);
    let asked = work.and_then(|work| Some(studio(cx)?.run(work, &waiting)));
    async move {
        match asked?.await {
            Ok(Done::Picture(picture)) => picture,
            _ => None,
        }
    }
}

fn close_other_videos(cx: &App) {
    if let Some(studio) = cx
        .try_global::<AppApi>()
        .and_then(|api| api.studio.as_ref())
    {
        studio.keep_only(live_video(cx).and_then(|live| live.path()));
    }
}

/// Opens the open video again for API calls, apart from playback.
pub(crate) struct ApiVideoDecoders(pub(crate) Arc<dyn VideoDecoderFactory>);

impl Global for ApiVideoDecoders {}

/// Tells the agents about every edit, so that a change proposed for an older text can't be applied.
pub(crate) fn watch_proposals(agent: AgentController, cx: &mut App) {
    let (sender, mut edits) = async_mpsc::unbounded();
    cx.global_mut::<AppApi>().events.subscribe(
        "ai:proposals".to_owned(),
        true,
        Vec::new(),
        ["document.changed".to_owned()],
        Box::new(move |event| {
            let edited = event.data();
            if let (Some(document), Some(revision)) =
                (edited["document"].as_u64(), edited["revision"].as_i64())
            {
                let _ = sender.unbounded_send((DocumentId(document), revision));
            }
        }),
    );
    cx.spawn(async move |_| {
        while let Some((document, revision)) = edits.next().await {
            agent.document_changed(document, revision);
        }
    })
    .detach();
}

pub(crate) fn install_api_host(user_folder: Option<&Path>, cx: &mut App) -> Arc<dyn AiApiHost> {
    if !cx.has_global::<AppApi>() {
        cx.set_global(AppApi::new(user_folder));
        watch_app(cx);
        observe_changes(cx);
    }

    let (sender, mut receiver) = async_mpsc::unbounded::<Job>();
    cx.spawn(async move |cx: &mut AsyncApp| {
        while let Some(job) = receiver.next().await {
            match job {
                Job::Call {
                    caller,
                    operation,
                    params,
                    reply,
                    ..
                } if is_about_package(&operation) => {
                    cx.spawn(async move |cx| {
                        let result = call_about_package(caller, operation, params, cx).await;
                        reply(result.map_err(|err| map_error(*err)));
                    })
                    .detach();
                }
                Job::Call {
                    caller,
                    operation,
                    params,
                    waiting,
                    reply,
                } => {
                    cx.spawn(async move |cx: &mut AsyncApp| {
                        let result = call_api(&caller, &operation, &params, &waiting, cx).await;
                        reply(result.map_err(|err| map_error(*err)));
                    })
                    .detach();
                }
                Job::WriteTarget {
                    caller,
                    params,
                    reply,
                } => {
                    let result = cx.update(|cx| {
                        cx.try_global::<AppApi>()
                            .and_then(|app_api| app_api.state.as_ref())
                            .and_then(|state| state.api.write_target(&caller, &params))
                    });
                    let _ = reply.send(result);
                }
                Job::Settle {
                    caller,
                    operation,
                    params,
                    reply,
                } => {
                    cx.spawn(async move |cx: &mut AsyncApp| {
                        let settled = settle(&caller, &operation, params, cx).await;
                        let _ = reply.send(settled.map_err(|err| map_error(*err)));
                    })
                    .detach();
                }
                Job::HoldsCodeOrSettings { path, reply } => {
                    let result = cx.update(|cx| holds_code_or_settings(&path, cx));
                    let _ = reply.send(result);
                }
            }
        }
    })
    .detach();

    let (answers, given) = mpsc::channel::<Answer>();
    let _ = thread::Builder::new()
        .name("api-answers".to_owned())
        .spawn(move || given.into_iter().for_each(|answer| answer()));

    Arc::new(AppAiApiHost {
        sender,
        answers,
        ui_thread: thread::current().id(),
    })
}
