use std::collections::{BTreeSet, HashMap};
use std::path::MAIN_SEPARATOR;
use std::rc::Rc;
use std::sync::{Arc, Mutex, MutexGuard};

use futures::channel::mpsc::{UnboundedSender, unbounded};
use gpui::{App, BorrowAppContext as _, Entity};
use hikari_ai::agent_controller::AgentController;
use hikari_ai::features::{AiFeatures, AiSettingsStore};
use hikari_ai::inline_controller::{
    InlineAiController, InlineDocumentHost, InlineLineEdit, ProjectTranslationModels,
};
use hikari_ai::review_controller::ReviewController;
use hikari_ai_ui::{
    AiReviewHub, InlineAiLayer, ReviewHubChanged, ReviewPanelRegistration, ReviewedDocumentEdited,
};
use hikari_api::Caller;
use hikari_dock::DockWorkspace;
use hikari_document::{
    Command, DocumentId, DocumentSession, Line, LineId, SharedLine, SubtitleDocument,
};
use hikari_panel_tabs::TabReview;
use hikari_settings::ids;
use hikari_shell::{
    PanelRegistrationStore, ProjectChanged, ProjectsHandle, SettingsHandle, WorkspaceEntity,
    WorkspaceHandle, active_shell_window, document_project, document_settings_window,
    status_bar_in,
};
use hikari_tools::translation_mode::translation_mode_on;
use hikari_tools_ui::{ORIGINAL_PANEL_NAME, translation_mode_on as is_translation_mode_on};
use serde_json::json;

use crate::api_host::with_api_host;

pub const INLINE_CALLER_ID: &str = "ai:inline";
const INLINE_CALLER_LABEL: &str = "AI";

#[derive(Clone, Default)]
struct DocSnapshot {
    document: Option<SubtitleDocument>,
    active: Option<LineId>,
    selected: Vec<LineId>,
    revision: i64,
    project: ProjectSnapshot,
}

/// What the Project of a Document's window says about translating.
#[derive(Clone, Default)]
struct ProjectSnapshot {
    folder: String,
    target_language: String,
    source_language: String,
    models: ProjectTranslationModels,
}

#[derive(Default)]
struct Snapshot {
    target: Option<u64>,
    docs: HashMap<u64, DocSnapshot>,
}

type SharedSnapshot = Arc<Mutex<Snapshot>>;

fn locked(snapshot: &Mutex<Snapshot>) -> MutexGuard<'_, Snapshot> {
    snapshot.lock().unwrap_or_else(|e| e.into_inner())
}

/// A Line's new fields, and the Line they were made for.
struct QueuedEdit {
    made_for: SharedLine,
    edit: InlineLineEdit,
}

enum HostRequest {
    Apply {
        document: u64,
        history_name: String,
        review_turn: String,
        edits: Vec<QueuedEdit>,
    },
    Select {
        document: u64,
        line: LineId,
    },
    WriteProjectFile {
        document: u64,
        name: String,
        data: String,
    },
}

/// The inline controller's view of the workspace: a snapshot of the documents it works on, and
/// writes queued back to the main thread, because the controller calls in from request threads.
struct AppInlineHost {
    snapshot: SharedSnapshot,
    requests: UnboundedSender<HostRequest>,
    agent: AgentController,
}

impl AppInlineHost {
    fn project(&self, doc_id: u64) -> ProjectSnapshot {
        self.with(|s| {
            s.docs
                .get(&doc_id)
                .map(|doc| doc.project.clone())
                .unwrap_or_default()
        })
    }

    fn with<R>(&self, f: impl FnOnce(&mut Snapshot) -> R) -> R {
        f(&mut locked(&self.snapshot))
    }
}

impl InlineDocumentHost for AppInlineHost {
    fn editing_target(&self) -> Option<u64> {
        self.with(|s| s.target)
    }

    fn document(&self, doc_id: u64) -> Option<SubtitleDocument> {
        self.with(|s| s.docs.get(&doc_id).and_then(|d| d.document.clone()))
    }

    fn selection(&self, doc_id: u64) -> (Option<LineId>, Vec<LineId>) {
        self.with(|s| {
            s.docs
                .get(&doc_id)
                .map(|d| (d.active, d.selected.clone()))
                .unwrap_or_default()
        })
    }

    fn revision(&self, doc_id: u64) -> i64 {
        self.with(|s| s.docs.get(&doc_id).map_or(0, |d| d.revision))
    }

    fn translation_mode(&self, doc_id: u64) -> bool {
        self.document(doc_id)
            .is_some_and(|document| translation_mode_on(&document))
    }

    fn project_folder(&self, doc_id: u64) -> String {
        self.project(doc_id).folder
    }

    fn target_language(&self, doc_id: u64) -> String {
        self.project(doc_id).target_language
    }

    fn source_language(&self, doc_id: u64) -> String {
        self.project(doc_id).source_language
    }

    fn project_models(&self, doc_id: u64) -> ProjectTranslationModels {
        self.project(doc_id).models
    }

    fn write_project_file(&self, doc_id: u64, name: &str, data: &str) {
        let _ = self.requests.unbounded_send(HostRequest::WriteProjectFile {
            document: doc_id,
            name: name.to_owned(),
            data: data.to_owned(),
        });
    }

    fn spend(&self, dollars: f64) {
        self.agent.spend(dollars);
    }

    fn spent_today(&self) -> f64 {
        self.agent.spent_today()
    }

    fn daily_cap(&self) -> f64 {
        self.agent.daily_cap()
    }

    fn apply_edits(
        &self,
        doc_id: u64,
        revision: i64,
        history_name: &str,
        review_turn: &str,
        edits: &[InlineLineEdit],
    ) -> bool {
        let queued = self.with(|s| {
            let doc = s.docs.get_mut(&doc_id)?;
            let document = doc.document.as_mut().filter(|_| doc.revision == revision)?;
            let mut queued = Vec::with_capacity(edits.len());
            for edit in edits {
                let Some(line) = document.line(edit.line_id).cloned() else {
                    continue;
                };
                let mut updated = (*line).clone();
                apply_fields(&mut updated, edit);
                document.replace_line(SharedLine::new(updated));
                queued.push(QueuedEdit {
                    made_for: line,
                    edit: edit.clone(),
                });
            }
            doc.revision += 1;
            Some(queued)
        });
        let Some(edits) = queued else {
            return false;
        };
        self.requests
            .unbounded_send(HostRequest::Apply {
                document: doc_id,
                history_name: history_name.to_owned(),
                review_turn: review_turn.to_owned(),
                edits,
            })
            .is_ok()
    }

    fn select_line(&self, doc_id: u64, line_id: LineId) {
        let _ = self.requests.unbounded_send(HostRequest::Select {
            document: doc_id,
            line: line_id,
        });
    }
}

fn apply_fields(line: &mut Line, edit: &InlineLineEdit) -> bool {
    let mut changed = false;
    if let Some(text) = &edit.text
        && line.text != text.as_bytes()
    {
        line.text = text.as_bytes().to_vec();
        changed = true;
    }
    if let Some(translation) = &edit.translation
        && line.translation != translation.as_bytes()
    {
        line.translation = translation.as_bytes().to_vec();
        changed = true;
    }
    if let Some(unconfirmed) = edit.unconfirmed
        && line.unconfirmed != unconfirmed
    {
        line.unconfirmed = unconfirmed;
        changed = true;
    }
    changed
}

fn project_snapshot(document: DocumentId, cx: &App) -> ProjectSnapshot {
    let folder = document_project(document, cx)
        .map(|project| project.root.to_string_lossy().replace(MAIN_SEPARATOR, "/"))
        .unwrap_or_default();
    let Some(settings) = cx.try_global::<SettingsHandle>().map(|h| h.0.read(cx)) else {
        return ProjectSnapshot {
            folder,
            ..ProjectSnapshot::default()
        };
    };
    let hub = settings.hub();
    let window = document_settings_window(document, cx);
    let models = [ids::TRANSLATION_TRANSLATOR, ids::TRANSLATION_REVIEWER];
    ProjectSnapshot {
        folder,
        target_language: hub.text(ids::TRANSLATION_TARGET_LANGUAGE, window),
        source_language: hub.text(ids::TRANSLATION_SOURCE_LANGUAGE, window),
        models: ProjectTranslationModels {
            translator: hub.text(ids::TRANSLATION_TRANSLATOR, window),
            reviewer: hub.text(ids::TRANSLATION_REVIEWER, window),
            waiting_for_trust: models.iter().any(|id| hub.waits_for_trust(id, window)),
        },
    }
}

fn document_snapshot(ws: &WorkspaceEntity, id: DocumentId, cx: &App) -> Option<DocSnapshot> {
    let session = ws.session(id, cx)?;
    let document = session.document();
    let selection = session.selection();
    let mut selected: Vec<LineId> = selection.selected.iter().copied().collect();
    selected.sort_by_key(|line| document.row(*line).unwrap_or(usize::MAX));
    Some(DocSnapshot {
        document: Some(document.clone()),
        active: selection.active,
        selected,
        revision: session.revision() as i64,
        project: project_snapshot(id, cx),
    })
}

/// Takes the editing target as it is now, and drops the documents the last run doesn't need.
fn catch_up(snapshot: &Mutex<Snapshot>, controller: &InlineAiController, cx: &App) {
    let Some(workspace) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) else {
        return;
    };
    let held: Vec<u64> = locked(snapshot).docs.keys().copied().collect();
    let needless: Vec<u64> = held
        .into_iter()
        .filter(|id| !controller.follows(*id))
        .collect();
    let ws = workspace.read(cx);
    let target = ws.active_document();
    let taken = target.and_then(|id| Some((id.0, document_snapshot(ws, id, cx)?)));
    let mut snapshot = locked(snapshot);
    for id in needless {
        snapshot.docs.remove(&id);
    }
    snapshot.docs.extend(taken);
    snapshot.target = target.map(|id| id.0);
}

/// Takes the Lines of a document the snapshot already holds, after they changed.
fn follow_edits(snapshot: &Mutex<Snapshot>, document: DocumentId, cx: &App) {
    let Some(workspace) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) else {
        return;
    };
    if let Some(session) = workspace.read(cx).session(document, cx)
        && let Some(held) = locked(snapshot).docs.get_mut(&document.0)
    {
        held.document = Some(session.document().clone());
        held.revision = session.revision() as i64;
    }
}

/// Which Lines of a queued write weren't written: `edited` ones no longer were as they were when
/// the AI's answer was accepted, and `failed` ones the document refused.
#[derive(Default)]
struct NotWritten {
    edited: Vec<LineId>,
    failed: Vec<LineId>,
}

fn is_as_it_was(now: &Line, made_for: &Line) -> bool {
    now.text == made_for.text && now.translation == made_for.translation
}

fn write_edits(
    id: DocumentId,
    history_name: &str,
    review_turn: &str,
    edits: Vec<QueuedEdit>,
    session: &mut DocumentSession,
    review: &ReviewController,
) -> NotWritten {
    let before = session.document().clone();
    let (edits, edited): (Vec<_>, Vec<_>) = edits.into_iter().partition(|queued| {
        let now = before.line(queued.edit.line_id);
        now.is_some_and(|now| is_as_it_was(now, &queued.made_for))
    });
    let mut not_written = NotWritten {
        edited: edited.iter().map(|queued| queued.edit.line_id).collect(),
        failed: Vec::new(),
    };
    if edits.is_empty() {
        return not_written;
    }
    let previous = session.content_id();
    let touches: BTreeSet<LineId> = edits.iter().map(|queued| queued.edit.line_id).collect();
    let command = Command::new(
        history_name.as_bytes().to_vec(),
        session.revision(),
        touches.clone(),
        false,
        |doc: &mut SubtitleDocument| {
            let mut changed = false;
            for QueuedEdit { edit, .. } in &edits {
                let Some(line) = doc.line(edit.line_id) else {
                    continue;
                };
                let mut updated = (**line).clone();
                if apply_fields(&mut updated, edit) {
                    changed |= doc.replace_line(SharedLine::new(updated));
                }
            }
            changed
        },
    );
    if session.run(command).is_err() {
        not_written.failed = touches.into_iter().collect();
        return not_written;
    }
    review.with_review_mut(|r| r.begin_turn(INLINE_CALLER_ID, review_turn, 0));
    review.record(
        id,
        INLINE_CALLER_ID,
        INLINE_CALLER_LABEL,
        history_name,
        &before,
        previous,
        session,
    );
    not_written
}

fn apply_request(
    request: HostRequest,
    review: &ReviewController,
    controller: &InlineAiController,
    cx: &mut App,
) {
    let Some(workspace) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) else {
        return;
    };
    match request {
        HostRequest::WriteProjectFile {
            document,
            name,
            data,
        } => {
            let caller = Caller {
                id: INLINE_CALLER_ID.to_owned(),
                label: INLINE_CALLER_LABEL.to_owned(),
                attached: vec![DocumentId(document)],
                reviewed: true,
                ..Caller::default()
            };
            let params = json!({ "document": document, "file": name, "data": data });
            let _ = with_api_host(cx, |api, host| {
                api.call(host, &caller, "translation.project_write", &params)
            });
        }
        HostRequest::Select { document, line } => {
            let workspace = workspace.read(cx);
            if workspace.active_document() == Some(DocumentId(document))
                && let Some(session) = workspace.session_entity(DocumentId(document))
            {
                session.update(cx, |s, cx| {
                    s.set_selection(hikari_document::Selection::single(line), cx);
                });
            }
        }
        HostRequest::Apply {
            document,
            history_name,
            review_turn,
            edits,
        } => {
            let id = DocumentId(document);
            let Some(session) = workspace.read(cx).session_entity(id) else {
                return;
            };
            let not_written = session.update(cx, |entity, cx| {
                entity.update_session(cx, |session| {
                    write_edits(id, &history_name, &review_turn, edits, session, review)
                })
            });
            controller.wrote(document, &not_written.edited, &not_written.failed);
        }
    }
}

/// The inline AI controller the settings bridge and the Repeat probe need.
pub struct AiReviewWiring {
    controller: InlineAiController,
}

impl AiReviewWiring {
    pub fn inline(&self) -> &InlineAiController {
        &self.controller
    }

    pub fn has_last_inline(&self) -> Arc<dyn Fn() -> bool + Send + Sync> {
        let controller = self.controller.clone();
        Arc::new(move || controller.on() && controller.ready().any && controller.last().is_some())
    }
}

/// Creates the Review panel, the inline AI controller and its window layer, and applies the writes
/// the controller queues.
pub fn install_ai_review(
    features: AiFeatures,
    settings: Arc<Mutex<AiSettingsStore>>,
    review: Arc<ReviewController>,
    agent: AgentController,
    cx: &mut App,
) -> AiReviewWiring {
    let hub = AiReviewHub::install(Arc::clone(&review), features.clone(), cx);
    let snapshot = SharedSnapshot::default();
    let (tx, rx) = unbounded::<HostRequest>();
    let host = Arc::new(AppInlineHost {
        snapshot: Arc::clone(&snapshot),
        requests: tx,
        agent,
    });
    let controller = InlineAiController::new(features, settings, host);
    let (asked, asking) = (Arc::clone(&snapshot), controller.clone());
    InlineAiLayer::install(
        controller.clone(),
        Rc::new(move |cx| catch_up(&asked, &asking, cx)),
        cx,
    );
    cx.update_global::<PanelRegistrationStore, _>(|panels, _| {
        panels.register(ReviewPanelRegistration);
    });
    follow_project(&controller, cx);
    let (edited, following) = (Arc::clone(&snapshot), controller.clone());
    cx.subscribe(&hub, move |_, event: &ReviewedDocumentEdited, cx| {
        let ReviewedDocumentEdited(document) = *event;
        if following.follows(document.0) {
            follow_edits(&edited, document, cx);
            following.refreshed();
        }
    })
    .detach();
    let mut was_on = false;
    cx.subscribe(&hub, move |hub, _: &ReviewHubChanged, cx| {
        let (on, waiting) = (hub.read(cx).on(), hub.read(cx).waiting(cx));
        for window in crate::panels::windows(cx) {
            if let Some(status_bar) = status_bar_in(window, cx) {
                status_bar.update(cx, |bar, cx| bar.set_review_waiting(waiting, cx));
            }
        }
        if was_on != on {
            was_on = on;
            cx.refresh_windows();
        }
    })
    .detach();
    let writing = controller.clone();
    cx.spawn(async move |cx| {
        use futures::StreamExt as _;
        let mut rx = rx;
        while let Some(request) = rx.next().await {
            cx.update(|cx| apply_request(request, &review, &writing, cx));
        }
    })
    .detach();
    AiReviewWiring { controller }
}

pub(crate) fn tab_reviews(hub: &Entity<AiReviewHub>, cx: &App) -> HashMap<DocumentId, TabReview> {
    let workspace = cx.global::<WorkspaceHandle>().0.read(cx);
    let hub = hub.read(cx);
    let review = |&document: &DocumentId| {
        let waiting = hub.waiting_in(document);
        let by_child = hub.waiting_by_child(document);
        (waiting > 0).then_some((document, TabReview { waiting, by_child }))
    };
    workspace
        .open_documents()
        .iter()
        .filter_map(review)
        .collect()
}

/// While the active window shows its Original text panel, AI translations show there and not over
/// the Grid. `dock` is one of the windows to follow.
pub(crate) fn follow_original_panel(dock: &Entity<DockWorkspace>, cx: &mut App) {
    let area = dock.read(cx).dock_area().clone();
    let floating = dock.read(cx).floating_host().clone();
    cx.observe(dock, |_, cx| place_translations(cx)).detach();
    cx.observe(&area, |_, cx| place_translations(cx)).detach();
    cx.observe(&floating, |_, cx| place_translations(cx))
        .detach();
}

fn place_translations(cx: &mut App) {
    let dock = crate::panels::dock(active_shell_window(cx), cx);
    let (Some(dock), Some(layer)) = (dock, InlineAiLayer::global(cx)) else {
        return;
    };
    let shown = is_translation_mode_on(cx) && dock.read(cx).is_panel_shown(ORIGINAL_PANEL_NAME, cx);
    layer.update(cx, |layer, cx| {
        layer.set_translation_shown_elsewhere(shown, cx);
    });
}

fn follow_project(controller: &InlineAiController, cx: &mut App) {
    if let Some(projects) = cx.try_global::<ProjectsHandle>().map(|h| h.0.clone()) {
        let controller = controller.clone();
        cx.subscribe(&projects, move |_, _: &ProjectChanged, _| {
            controller.project_changed();
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;

    use futures::channel::mpsc::UnboundedReceiver;
    use gpui::{AppContext as _, TestAppContext};
    use hikari_ai::features::AiFeaturePorts;
    use hikari_ass::load_ass;
    use hikari_settings::MemoryStorage;

    use super::*;

    const TRANSLATED: &[u8] = b"[Script Info]\nTLMode: Yes\n\n[Events]\n\
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,Hello\n\
Dialogue: 0,0:00:03.00,0:00:04.00,Default,,0,0,0,,Bye\n";

    struct Inline {
        workspace: Entity<WorkspaceEntity>,
        document: DocumentId,
        host: Arc<AppInlineHost>,
        controller: InlineAiController,
        features: AiFeatures,
        settings: Arc<Mutex<AiSettingsStore>>,
        queued: UnboundedReceiver<HostRequest>,
    }

    fn agent(
        features: &AiFeatures,
        settings: &Arc<Mutex<AiSettingsStore>>,
        folder: &Path,
    ) -> AgentController {
        AgentController::new(
            features.clone(),
            Arc::clone(settings),
            Arc::new(NoWorkspace),
            Some(folder.to_path_buf()),
        )
    }

    impl Inline {
        fn new(folder: &Path, cx: &mut TestAppContext) -> Self {
            let _ = std::fs::remove_dir_all(folder);
            let workspace = cx.new(|_| WorkspaceEntity::new());
            let document = workspace.update(cx, |ws, cx| {
                ws.create_unsaved(SubtitleDocument::new(load_ass(TRANSLATED).document), cx)
            });
            let mut store = AiSettingsStore::new(MemoryStorage::default());
            store.set(ids::AI_OFF, false).expect("switch AI on");
            store
                .set(ids::AI_AGENT_DAILY_CAP_CENTS, 50)
                .expect("a daily cap");
            let settings = Arc::new(Mutex::new(store));
            let features = AiFeatures::new(Arc::clone(&settings), AiFeaturePorts::default());
            let (requests, queued) = unbounded();
            let host = Arc::new(AppInlineHost {
                snapshot: SharedSnapshot::default(),
                requests,
                agent: agent(&features, &settings, folder),
            });
            let controller =
                InlineAiController::new(features.clone(), Arc::clone(&settings), host.clone());
            cx.update(|cx| {
                cx.set_global(WorkspaceHandle(workspace.clone()));
                catch_up(&host.snapshot, &controller, cx);
            });
            Self {
                workspace,
                document,
                host,
                controller,
                features,
                settings,
                queued,
            }
        }

        fn lines(&self) -> Vec<LineId> {
            let document = self.host.document(self.document.0).expect("document");
            document.lines().map(|line| line.id).collect()
        }

        fn translate(&self, edits: &[(LineId, &str)]) {
            let edits: Vec<InlineLineEdit> = edits
                .iter()
                .map(|(line, translation)| InlineLineEdit {
                    line_id: *line,
                    text: None,
                    translation: Some((*translation).to_owned()),
                    unconfirmed: Some(true),
                })
                .collect();
            let id = self.document.0;
            let revision = self.host.revision(id);
            assert!(
                self.host
                    .apply_edits(id, revision, "Translate", "Translate", &edits)
            );
        }

        fn write(&mut self, cx: &mut TestAppContext) {
            let request = self.queued.try_recv().expect("the write is queued");
            let review = ReviewController::new();
            cx.update(|cx| apply_request(request, &review, &self.controller, cx));
        }

        fn line(&self, line: LineId, cx: &TestAppContext) -> Line {
            cx.read(|cx| {
                let session = self.workspace.read(cx).session(self.document, cx);
                let session = session.expect("session");
                (**session.document().line(line).expect("line")).clone()
            })
        }
    }

    #[gpui::test]
    fn translating_keeps_the_original_and_counts_to_the_daily_cap(cx: &mut TestAppContext) {
        let folder = std::env::temp_dir().join(format!("hikari-inline-{}", std::process::id()));
        let mut inline = Inline::new(&folder, cx);
        assert!(inline.host.translation_mode(inline.document.0));
        let first = inline.lines()[0];
        inline.translate(&[(first, "Bonjour")]);
        inline.write(cx);
        let line = inline.line(first, cx);
        assert_eq!(
            (line.text.as_slice(), line.translation.as_slice()),
            (&b"Hello"[..], &b"Bonjour"[..])
        );
        assert!(line.unconfirmed);

        let host = &inline.host;
        assert!(host.spent_today() < host.daily_cap());
        host.spend(0.75);
        assert_eq!((host.spent_today(), host.daily_cap()), (0.75, 0.5));
        assert_eq!(
            agent(&inline.features, &inline.settings, &folder).spent_today(),
            0.75,
            "it is still there after a restart"
        );
        std::fs::remove_dir_all(&folder).expect("clean up");
    }

    #[gpui::test]
    fn a_line_changed_before_the_answer_is_written_stays_as_the_user_has_it(
        cx: &mut TestAppContext,
    ) {
        let folder = std::env::temp_dir().join(format!("hikari-between-{}", std::process::id()));
        let mut inline = Inline::new(&folder, cx);
        let lines = inline.lines();
        inline.translate(&[(lines[0], "Bonjour"), (lines[1], "Au revoir")]);
        let session = inline
            .workspace
            .read_with(cx, |ws, _| ws.session_entity(inline.document));
        session.expect("session").update(cx, |entity, cx| {
            let typed = Command::new(
                b"Translate a line".to_vec(),
                entity.session().revision(),
                BTreeSet::from([lines[0]]),
                false,
                |doc: &mut SubtitleDocument| {
                    let mut line = (**doc.line(lines[0]).expect("line")).clone();
                    line.translation = b"Salut".to_vec();
                    doc.replace_line(SharedLine::new(line))
                },
            );
            entity.run(typed, cx).expect("the user's edit");
        });
        inline.write(cx);
        assert_eq!(inline.line(lines[0], cx).translation, b"Salut");
        assert!(!inline.line(lines[0], cx).unconfirmed);
        assert_eq!(inline.line(lines[1], cx).translation, b"Au revoir");
        let _ = std::fs::remove_dir_all(&folder);
    }

    struct NoWorkspace;

    impl hikari_ai::agent_controller::AgentWorkspaceHost for NoWorkspace {}
}
