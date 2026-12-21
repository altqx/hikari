use std::collections::HashMap;
use std::fs::File;
use std::io::Read as _;
use std::sync::{Arc, mpsc};

use futures::StreamExt as _;
use futures::channel::mpsc as async_mpsc;
use gpui::{App, AsyncApp, BorrowAppContext, Entity, Global, Subscription};
use hikari_ai::review_controller::ReviewController;
use hikari_ai::{AiApiHost, ApiCaller, ApiError, api_errors};
use hikari_ai_ui::review::AiReviewHub;
use hikari_api::{
    Access, AiReviewHost, Api, ApiError as HikariApiError, ApiHost, Caller, DocumentHost,
    FROZEN_REFERENCE_JSON, Registry, WorkspaceDocument,
};
use hikari_document::{
    ContentId, DocumentId, DocumentSession, Selection, SessionGenerations, SubtitleDocument,
};
use hikari_shell::{
    DocumentSessionChanged, DocumentSessionEntity, I18nHandle, WorkspaceChanged, WorkspaceEntity,
    WorkspaceHandle,
};
use serde_json::{Value, json};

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

const MAX_STAGED_BEFORE_BYTES: usize = 16 * 1024 * 1024 + 1;

pub(crate) struct AppApi {
    api: Option<Api>,
    _workspace_sub: Option<Subscription>,
    session_subs: HashMap<DocumentId, Subscription>,
}

impl Global for AppApi {}

impl AppApi {
    fn new() -> Self {
        Self {
            api: Some(Api::new()),
            _workspace_sub: None,
            session_subs: HashMap::new(),
        }
    }
}

struct DocumentsPort {
    documents: Vec<WorkspaceDocument>,
    editing_target: Option<DocumentId>,
    sessions: HashMap<DocumentId, DocumentSession>,
    committed: Vec<DocumentId>,
}

impl DocumentHost for DocumentsPort {
    fn documents(&self) -> Vec<WorkspaceDocument> {
        self.documents.clone()
    }

    fn editing_target(&self) -> Option<DocumentId> {
        self.editing_target
    }

    fn reference(&self) -> Option<DocumentId> {
        None
    }

    fn session(&self, document: DocumentId) -> Option<&DocumentSession> {
        self.sessions.get(&document)
    }

    fn session_mut(&mut self, document: DocumentId) -> Option<&mut DocumentSession> {
        self.sessions.get_mut(&document)
    }

    fn select(&mut self, document: DocumentId, selection: Selection) -> bool {
        let Some(session) = self.sessions.get_mut(&document) else {
            return false;
        };
        session.set_selection(selection);
        true
    }

    fn committed(&mut self, document: DocumentId) {
        if !self.committed.contains(&document) {
            self.committed.push(document);
        }
    }
}

struct ReviewPort {
    controller: Arc<ReviewController>,
    caller_id: String,
    caller_label: String,
}

fn read_bounded(path: &str, limit: usize) -> Option<Vec<u8>> {
    let file = File::open(path).ok()?;
    let mut buf = Vec::new();
    file.take(limit as u64).read_to_end(&mut buf).ok()?;
    Some(buf)
}

impl AiReviewHost for ReviewPort {
    fn stage_file_write(
        &mut self,
        handle: &str,
        name: &str,
        path: &str,
        bytes: &[u8],
    ) -> Result<Value, String> {
        let before = read_bounded(path, MAX_STAGED_BEFORE_BYTES);
        self.controller.with_review_mut(|review| {
            review.stage_file(
                &self.caller_id,
                &self.caller_label,
                path,
                name,
                before,
                bytes,
            );
        });
        self.controller.notify_current_changed();
        Ok(json!({
            "file": handle,
            "size": bytes.len(),
            "staged": true,
        }))
    }

    fn stage_document_edit(
        &mut self,
        _document: DocumentId,
        _edits: &Value,
        _summary: &str,
    ) -> Result<Value, String> {
        Err("Document edits are applied with document.apply.".to_owned())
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

fn is_api_busy(cx: &App) -> bool {
    cx.try_global::<AppApi>()
        .is_none_or(|state| state.api.is_none())
}

pub(crate) fn with_api_host<R>(
    cx: &mut App,
    caller: Option<&Caller>,
    f: impl FnOnce(&mut Api, &mut ApiHost<'_>) -> R,
) -> R {
    let mut api = cx.update_global::<AppApi, _>(|state, _| {
        state
            .api
            .take()
            .expect("AppApi cannot be entered recursively")
    });

    let mut taken: Vec<(
        DocumentId,
        Entity<DocumentSessionEntity>,
        SessionGenerations,
    )> = Vec::new();
    let mut documents_port = if let Some(workspace) =
        cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone())
    {
        let (editing_target, specs): (
            Option<DocumentId>,
            Vec<(WorkspaceDocument, Entity<DocumentSessionEntity>)>,
        ) = {
            let untitled = untitled_title(cx);
            let ws = workspace.read(cx);
            let editing_target = ws.active_document();
            let specs = ws
                .open_documents()
                .iter()
                .filter_map(|&id| {
                    let entity = ws.session_entity(id)?;
                    let dest = ws.destination(id);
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

    let out = {
        let mut host = ApiHost {
            documents: documents_port.as_mut().map(|p| p as &mut dyn DocumentHost),
            review: review_port.as_mut().map(|p| p as &mut dyn AiReviewHost),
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
    });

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

pub(crate) fn install_api_host(cx: &mut App) -> Arc<dyn AiApiHost> {
    if !cx.has_global::<AppApi>() {
        cx.set_global(AppApi::new());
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

#[cfg(test)]
mod tests {
    use std::sync::{Arc, Mutex};

    use gpui::{AppContext as _, TestAppContext};
    use hikari_ai::features::{AiFeaturePorts, AiFeatures, AiSettingsStore};
    use hikari_ai::review_controller::ReviewController;
    use hikari_ai_ui::review::AiReviewHub;
    use hikari_api::Caller;
    use hikari_ass::load_ass;
    use hikari_document::SubtitleDocument;
    use hikari_settings::MemoryStorage;
    use hikari_shell::{WorkspaceEntity, WorkspaceHandle};
    use serde_json::json;

    use super::{install_api_host, with_api_host};

    const SAMPLE_ASS: &[u8] = concat!(
        "[Script Info]\n",
        "Title: Test\n",
        "ScriptType: v4.00+\n",
        "\n",
        "[Events]\n",
        "Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n",
        "Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,Hello\n",
    )
    .as_bytes();

    #[gpui::test]
    fn reviewed_document_apply_updates_session_history_and_review(cx: &mut TestAppContext) {
        let workspace = cx.new(|_| WorkspaceEntity::new());
        let doc_id = workspace.update(cx, |ws, cx| {
            ws.create_unsaved(SubtitleDocument::new(load_ass(SAMPLE_ASS).document), cx)
        });
        let session_entity = cx.read(|cx| {
            workspace
                .read(cx)
                .session_entity(doc_id)
                .expect("document session entity")
        });

        let review_controller = Arc::new(ReviewController::new());
        let _host = cx.update(|cx| {
            cx.set_global(WorkspaceHandle(workspace.clone()));
            let settings = Arc::new(Mutex::new(AiSettingsStore::new(MemoryStorage::default())));
            let features = AiFeatures::new(settings, AiFeaturePorts::default());
            AiReviewHub::install(Arc::clone(&review_controller), features, cx);
            install_api_host(cx)
        });

        let (revision, line_id, steps_before) = cx.read(|cx| {
            let doc = session_entity.read(cx);
            let line = doc.document().lines().next().expect("initial line").id;
            (doc.session().revision(), line.0, doc.history_steps().len())
        });

        let caller = Caller {
            id: "ai".to_owned(),
            label: "AI".to_owned(),
            reviewed: true,
            ..Caller::default()
        };
        let params = json!({
            "revision": revision,
            "name": "Fix wording",
            "edits": [
                {
                    "op": "set_line",
                    "line": line_id,
                    "fields": { "text": "Updated" }
                },
                {
                    "op": "insert_line",
                    "after": line_id,
                    "fields": { "text": "Second" }
                }
            ]
        });

        let result = cx.update(|cx| {
            with_api_host(cx, Some(&caller), |api, host| {
                api.call(host, &caller, "document.apply", &params)
            })
        });
        let value = result.expect("document.apply should succeed");
        assert_eq!(value["changed"], json!(true));

        let (texts, steps_after) = cx.read(|cx| {
            let doc = session_entity.read(cx);
            let texts: Vec<Vec<u8>> = doc
                .document()
                .lines()
                .map(|line| line.text.clone())
                .collect();
            (texts, doc.history_steps().len())
        });
        assert_eq!(texts, vec![b"Updated".to_vec(), b"Second".to_vec()]);
        assert_eq!(steps_after, steps_before + 1);

        let changes = review_controller.with_review(|review| {
            review
                .changes(doc_id)
                .into_iter()
                .map(|c| (c.caller.clone(), c.name.clone(), c.items.len()))
                .collect::<Vec<_>>()
        });
        assert_eq!(
            changes,
            vec![("AI".to_owned(), "Fix wording".to_owned(), 2)]
        );
    }
}
