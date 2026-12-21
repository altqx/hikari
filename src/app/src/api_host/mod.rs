mod ports;
#[cfg(test)]
mod tests;

use std::cell::RefCell;
use std::collections::HashMap;
use std::path::Path;
use std::rc::Rc;
use std::sync::{Arc, mpsc};

use futures::StreamExt as _;
use futures::channel::mpsc as async_mpsc;
use gpui::{App, AsyncApp, BorrowAppContext, Entity, Global, Subscription};
use hikari_ai::{AiApiHost, ApiCaller, ApiError, api_errors};
use hikari_ai_ui::review::AiReviewHub;
use hikari_api::folder_skills::{SkillHost, SkillTiers};
use hikari_api::{
    Access, AiReviewHost, Api, ApiError as HikariApiError, ApiHost, Caller, DocumentHost,
    FROZEN_REFERENCE_JSON, ProjectState, Registry, SettingsHost, WorkspaceDocument,
};
use hikari_document::{DocumentId, SessionGenerations};
use hikari_settings::{Defaults, Hub};
use hikari_shell::{
    DocumentSessionChanged, DocumentSessionEntity, I18nHandle, ProjectChanged, ProjectsHandle,
    SettingsHandle, WorkspaceChanged, WorkspaceEntity, WorkspaceHandle, active_project,
    document_project, document_settings_window,
};
use hikari_tools::translation_project::honya_folder_for_document;
use serde_json::Value;

use ports::{
    AppCell, DocumentsPort, FilesPort, ProjectPort, ReviewPort, SettingsPort, TranslationPort,
};

fn untitled_title(cx: &App) -> String {
    match cx.try_global::<I18nHandle>() {
        Some(handle) => handle
            .0
            .read(cx)
            .runtime()
            .get("documents-untitled")
            .into_owned(),
        None => hikari_i18n::I18n::bundled()
            .get("documents-untitled")
            .into_owned(),
    }
}

pub(super) type AfterCallAction = Box<dyn FnOnce(&mut App)>;
pub(super) type AfterCallQueue = Rc<RefCell<Vec<AfterCallAction>>>;

pub(crate) struct AppApi {
    api: Option<Api>,
    skills: Option<SkillTiers>,
    seen_project: Option<ProjectState>,
    _workspace_sub: Option<Subscription>,
    _projects_sub: Option<Subscription>,
    session_subs: HashMap<DocumentId, Subscription>,
}

impl Global for AppApi {}

impl AppApi {
    fn new(user_folder: Option<&Path>) -> Self {
        let skills = user_folder
            .filter(|folder| !folder.as_os_str().is_empty())
            .map(|folder| SkillTiers::new(folder.join("ai").join("skills")));
        Self {
            api: Some(Api::new()),
            skills,
            seen_project: None,
            _workspace_sub: None,
            _projects_sub: None,
            session_subs: HashMap::new(),
        }
    }
}

fn current_project(cx: &App) -> Option<ProjectState> {
    active_project(cx).map(|project| ProjectState {
        name: project.name,
        root: project.root.to_string_lossy().into_owned(),
        trusted: project.trusted,
    })
}

fn is_api_busy(cx: &App) -> bool {
    cx.try_global::<AppApi>()
        .is_none_or(|state| state.api.is_none())
}

pub(crate) fn with_api_host<R>(
    cx: &mut App,
    caller: Option<&Caller>,
    f: impl FnOnce(&mut Api, &mut ApiHost<'_>) -> R,
) -> R {
    let (mut api, skills) = cx.update_global::<AppApi, _>(|state, _| {
        let api = state
            .api
            .take()
            .expect("AppApi cannot be entered recursively");
        let skills = state.skills.take();
        (api, skills)
    });
    let after: AfterCallQueue = Rc::new(RefCell::new(Vec::new()));

    let mut taken: Vec<(
        DocumentId,
        Entity<DocumentSessionEntity>,
        SessionGenerations,
    )> = Vec::new();
    let mut translation_folders = HashMap::new();
    let mut documents_port = if let Some(workspace) =
        cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone())
    {
        let (editing_target, specs): (
            Option<DocumentId>,
            Vec<(WorkspaceDocument, Entity<DocumentSessionEntity>)>,
        ) = {
            let untitled = untitled_title(cx);
            let settings_entity = cx.try_global::<SettingsHandle>().map(|h| h.0.clone());
            let default_hub = settings_entity
                .is_none()
                .then(|| Hub::new(Defaults::default()));
            let settings_hub = match &settings_entity {
                Some(entity) => entity.read(cx).hub(),
                None => default_hub.as_ref().expect("created when settings missing"),
            };
            let ws = workspace.read(cx);
            let editing_target = ws.active_document();
            let specs = ws
                .open_documents()
                .iter()
                .filter_map(|&id| {
                    let entity = ws.session_entity(id)?;
                    let dest = ws.destination(id);
                    let settings_window = document_settings_window(id, cx);
                    let project = document_project(id, cx);
                    if let Some(folder) = honya_folder_for_document(
                        settings_hub,
                        settings_window,
                        project.as_ref().map(|p| p.root.as_path()),
                        entity.read(cx).document(),
                        dest,
                    ) {
                        translation_folders.insert(id, folder.to_string_lossy().into_owned());
                    }
                    let title = dest
                        .and_then(|p| p.file_name())
                        .and_then(|s| s.to_str())
                        .map(str::to_owned)
                        .unwrap_or_else(|| untitled.clone());
                    let path = dest.map(|p| p.to_string_lossy().into_owned());
                    Some((
                        WorkspaceDocument {
                            id,
                            title,
                            path,
                            plugin_format: None,
                        },
                        entity,
                    ))
                })
                .collect();
            (editing_target, specs)
        };

        let mut documents = Vec::with_capacity(specs.len());
        let mut sessions = HashMap::with_capacity(specs.len());
        for (doc, entity) in specs {
            let (session, before) = entity.update(cx, |doc_entity, _| doc_entity.take_session());
            sessions.insert(doc.id, session);
            taken.push((doc.id, entity, before));
            documents.push(doc);
        }
        Some(DocumentsPort {
            documents,
            editing_target,
            sessions,
            committed: Vec::new(),
        })
    } else {
        None
    };

    let mut review_port = AiReviewHub::global(cx).map(|hub| ReviewPort {
        controller: Arc::clone(hub.read(cx).controller()),
        caller_id: caller.map(|c| c.id.clone()).unwrap_or_default(),
        caller_label: caller.map(|c| c.label.clone()).unwrap_or_default(),
    });
    let mut files_port = FilesPort;
    let project_port = ProjectPort {
        project: current_project(cx),
    };
    let translation_port = TranslationPort {
        folders: translation_folders,
    };
    let has_settings = cx.has_global::<SettingsHandle>();

    let out = {
        let cx_cell = RefCell::new(&mut *cx);
        let app_cell = AppCell::new(&cx_cell);
        let mut settings_port = has_settings.then(|| SettingsPort {
            cx: app_cell,
            after: Rc::clone(&after),
        });
        let mut host = ApiHost {
            documents: documents_port.as_mut().map(|p| p as &mut dyn DocumentHost),
            settings: settings_port.as_mut().map(|p| p as &mut dyn SettingsHost),
            files: Some(&mut files_port),
            review: review_port.as_mut().map(|p| p as &mut dyn AiReviewHost),
            skills: skills.as_ref().map(|s| s as &dyn SkillHost),
            project: Some(&project_port),
            translation: Some(&translation_port),
            ..ApiHost::default()
        };
        f(&mut api, &mut host)
    };

    if let Some(mut port) = documents_port {
        for (id, entity, before) in taken {
            if let Some(session) = port.sessions.remove(&id) {
                entity.update(cx, |doc_entity, cx| {
                    doc_entity.return_session(session, before, cx);
                });
            }
        }
    }

    cx.update_global::<AppApi, _>(|state, _| {
        state.api = Some(api);
        state.skills = skills;
    });

    for action in after.take() {
        action(cx);
    }

    out
}

enum Job {
    Call {
        caller: Caller,
        operation: String,
        params: Value,
        reply: mpsc::SyncSender<Result<Value, ApiError>>,
    },
    WriteTarget {
        caller: Caller,
        params: Value,
        reply: mpsc::SyncSender<Option<String>>,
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
        Value::Object(ref map) if map.is_empty() => None,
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

struct AppAiApiHost {
    sender: async_mpsc::UnboundedSender<Job>,
}

impl AiApiHost for AppAiApiHost {
    fn call(&self, caller: &ApiCaller, method: &str, params: Value) -> Result<Value, ApiError> {
        let (tx, rx) = mpsc::sync_channel(1);
        let job = Job::Call {
            caller: to_api_caller(caller),
            operation: method.to_owned(),
            params,
            reply: tx,
        };
        if self.sender.unbounded_send(job).is_err() {
            return Err(unavailable_error());
        }
        rx.recv().unwrap_or_else(|_| Err(unavailable_error()))
    }

    fn is_write_operation(&self, method: &str) -> bool {
        Registry::global()
            .find(method)
            .is_some_and(|op| op.access == Access::Write)
    }

    fn write_target(&self, caller: &ApiCaller, params: &Value) -> Option<String> {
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

    fn operation_summary(&self, method: &str) -> Option<String> {
        Registry::global().find(method).map(|op| op.summary.clone())
    }

    fn api_reference(&self) -> Value {
        serde_json::from_str(FROZEN_REFERENCE_JSON)
            .expect("embedded reference-v1.json must be valid JSON")
    }
}

fn watch_sessions(workspace: &Entity<WorkspaceEntity>, cx: &mut App) {
    let entries: Vec<(DocumentId, Entity<DocumentSessionEntity>)> = {
        let ws = workspace.read(cx);
        ws.open_documents()
            .iter()
            .filter_map(|&id| ws.session_entity(id).map(|entity| (id, entity)))
            .collect()
    };
    let open: Vec<DocumentId> = entries.iter().map(|(id, _)| *id).collect();
    let missing: Vec<(DocumentId, Entity<DocumentSessionEntity>)> =
        cx.update_global::<AppApi, _>(|state, _| {
            state.session_subs.retain(|id, _| open.contains(id));
            entries
                .into_iter()
                .filter(|(id, _)| !state.session_subs.contains_key(id))
                .collect()
        });
    for (id, entity) in missing {
        let sub = cx.subscribe(&entity, move |_, event: &DocumentSessionChanged, cx| {
            if is_api_busy(cx) || (!event.diff.document && !event.diff.selection) {
                return;
            }
            let doc_changed = event.diff.document;
            let sel_changed = event.diff.selection;
            with_api_host(cx, None, |api, host| {
                if doc_changed {
                    api.document_changed(host, id);
                }
                if sel_changed {
                    api.selection_changed(host, id);
                }
            });
        });
        cx.update_global::<AppApi, _>(|state, _| {
            state.session_subs.insert(id, sub);
        });
    }
}

pub(crate) fn install_api_host(user_folder: Option<&Path>, cx: &mut App) -> Arc<dyn AiApiHost> {
    if !cx.has_global::<AppApi>() {
        cx.set_global(AppApi::new(user_folder));
    }

    if let Some(workspace) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) {
        let workspace_sub = cx.subscribe(&workspace, |ws, _: &WorkspaceChanged, cx| {
            watch_sessions(&ws, cx);
            if !is_api_busy(cx) {
                with_api_host(cx, None, |api, host| api.documents_changed(host));
            }
        });
        cx.update_global::<AppApi, _>(|state, _| {
            state._workspace_sub = Some(workspace_sub);
        });
        watch_sessions(&workspace, cx);
    }

    if let Some(projects) = cx.try_global::<ProjectsHandle>().map(|h| h.0.clone()) {
        let projects_sub = cx.subscribe(&projects, |_, _: &ProjectChanged, cx| {
            if is_api_busy(cx) {
                return;
            }
            let now = current_project(cx);
            let changed = cx.update_global::<AppApi, _>(|state, _| {
                if state.seen_project == now {
                    false
                } else {
                    state.seen_project = now;
                    true
                }
            });
            if changed {
                with_api_host(cx, None, |api, host| api.project_changed(host));
            }
        });
        let initial = current_project(cx);
        cx.update_global::<AppApi, _>(|state, _| {
            state.seen_project = initial;
            state._projects_sub = Some(projects_sub);
        });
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
                } => {
                    let result = cx.update(|cx| {
                        with_api_host(cx, Some(&caller), |api, host| {
                            api.call(host, &caller, &operation, &params)
                                .map_err(|err| map_error(*err))
                        })
                    });
                    let _ = reply.send(result);
                }
                Job::WriteTarget {
                    caller,
                    params,
                    reply,
                } => {
                    let result = cx.update(|cx| {
                        cx.try_global::<AppApi>()
                            .and_then(|state| state.api.as_ref())
                            .and_then(|api| api.write_target(&caller, &params))
                    });
                    let _ = reply.send(result);
                }
            }
        }
    })
    .detach();

    Arc::new(AppAiApiHost { sender })
}
