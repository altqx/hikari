use std::collections::{BTreeSet, HashMap};
use std::path::MAIN_SEPARATOR;
use std::sync::{Arc, Mutex};

use futures::channel::mpsc::{UnboundedSender, unbounded};
use gpui::{App, BorrowAppContext as _, Entity};
use hikari_ai::agent_controller::AgentController;
use hikari_ai::features::{AiFeatures, AiSettingsStore};
use hikari_ai::inline_controller::{
    InlineAiController, InlineDocumentHost, InlineLineEdit, ProjectTranslationModels,
};
use hikari_ai::review_controller::ReviewController;
use hikari_ai_ui::{AiReviewHub, InlineAiLayer, ReviewHubChanged, ReviewPanelRegistration};
use hikari_api::Caller;
use hikari_dock::DockWorkspace;
use hikari_document::{Command, DocumentId, LineId, SharedLine, SubtitleDocument};
use hikari_panel_tabs::TabReview;
use hikari_settings::ids;
use hikari_shell::{
    PanelRegistrationStore, ProjectChanged, ProjectsHandle, SettingsHandle, StatusBarHandle,
    WorkspaceHandle, document_project, document_settings_window,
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

enum HostRequest {
    Apply {
        document: u64,
        history_name: String,
        review_turn: String,
        edits: Vec<InlineLineEdit>,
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

/// The inline controller's view of the workspace: a snapshot refreshed on the main thread, and
/// writes queued back to it, because the controller calls in from request threads.
struct AppInlineHost {
    snapshot: Arc<Mutex<Snapshot>>,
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
        f(&mut self.snapshot.lock().unwrap_or_else(|e| e.into_inner()))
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
        let accepted = self.with(|s| {
            let Some(doc) = s.docs.get_mut(&doc_id) else {
                return false;
            };
            if doc.revision != revision {
                return false;
            }
            if let Some(document) = doc.document.as_mut() {
                for edit in edits {
                    if let Some(line) = document.line(edit.line_id) {
                        let mut updated = (**line).clone();
                        apply_fields(&mut updated, edit);
                        document.replace_line(SharedLine::new(updated));
                    }
                }
            }
            doc.revision += 1;
            true
        });
        accepted
            && self
                .requests
                .unbounded_send(HostRequest::Apply {
                    document: doc_id,
                    history_name: history_name.to_owned(),
                    review_turn: review_turn.to_owned(),
                    edits: edits.to_vec(),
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

fn apply_fields(line: &mut hikari_document::Line, edit: &InlineLineEdit) -> bool {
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

fn refresh_snapshot(snapshot: &Mutex<Snapshot>, cx: &App) {
    let Some(workspace) = cx.try_global::<WorkspaceHandle>().map(|h| h.0.clone()) else {
        return;
    };
    let ws = workspace.read(cx);
    let mut next = Snapshot {
        target: ws.active_document().map(|d| d.0),
        docs: HashMap::new(),
    };
    for &id in ws.open_documents() {
        let Some(session) = ws.session(id, cx) else {
            continue;
        };
        let document = session.document();
        let selection = session.selection();
        let mut selected: Vec<LineId> = selection.selected.iter().copied().collect();
        selected.sort_by_key(|l| document.row(*l).unwrap_or(usize::MAX));
        next.docs.insert(
            id.0,
            DocSnapshot {
                document: Some(document.clone()),
                active: selection.active,
                selected,
                revision: session.revision() as i64,
                project: project_snapshot(id, cx),
            },
        );
    }
    *snapshot.lock().unwrap_or_else(|e| e.into_inner()) = next;
}

fn apply_request(request: HostRequest, review: &ReviewController, cx: &mut App) {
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
            session.update(cx, |entity, cx| {
                entity.update_session(cx, |s| {
                    let before = s.document().clone();
                    let previous = s.content_id();
                    let touches: BTreeSet<LineId> = edits.iter().map(|e| e.line_id).collect();
                    let command = Command::new(
                        history_name.clone().into_bytes(),
                        s.revision(),
                        touches,
                        false,
                        |doc: &mut SubtitleDocument| {
                            let mut changed = false;
                            for edit in &edits {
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
                    if s.run(command).is_ok() {
                        review.with_review_mut(|r| {
                            r.begin_turn(INLINE_CALLER_ID, review_turn.as_str(), 0)
                        });
                        review.record(
                            id,
                            INLINE_CALLER_ID,
                            INLINE_CALLER_LABEL,
                            &history_name,
                            &before,
                            previous,
                            s,
                        );
                    }
                });
            });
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

/// Creates the Review panel, the inline AI controller and its window layer, and keeps the inline
/// host's snapshot current while applying its queued writes.
pub fn install_ai_review(
    features: AiFeatures,
    settings: Arc<Mutex<AiSettingsStore>>,
    review: Arc<ReviewController>,
    agent: AgentController,
    cx: &mut App,
) -> AiReviewWiring {
    let hub = AiReviewHub::install(Arc::clone(&review), features.clone(), cx);
    let snapshot = Arc::new(Mutex::new(Snapshot::default()));
    refresh_snapshot(&snapshot, cx);
    let (tx, rx) = unbounded::<HostRequest>();
    let host = Arc::new(AppInlineHost {
        snapshot: Arc::clone(&snapshot),
        requests: tx,
        agent,
    });
    let controller = InlineAiController::new(features, settings, host);
    InlineAiLayer::install(controller.clone(), cx);
    cx.update_global::<PanelRegistrationStore, _>(|panels, _| {
        panels.register(ReviewPanelRegistration);
    });
    follow_project(&snapshot, &controller, cx);
    let snap = Arc::clone(&snapshot);
    let mut was_on = false;
    cx.subscribe(&hub, move |hub, _: &ReviewHubChanged, cx| {
        refresh_snapshot(&snap, cx);
        let (on, waiting) = (hub.read(cx).on(), hub.read(cx).waiting(cx));
        if let Some(status_bar) = cx.try_global::<StatusBarHandle>().map(|h| h.0.clone()) {
            status_bar.update(cx, |bar, cx| bar.set_review_waiting(waiting, cx));
        }
        if was_on != on {
            was_on = on;
            cx.refresh_windows();
        }
    })
    .detach();
    cx.spawn(async move |cx| {
        use futures::StreamExt as _;
        let mut rx = rx;
        while let Some(request) = rx.next().await {
            cx.update(|cx| {
                apply_request(request, &review, cx);
                refresh_snapshot(&snapshot, cx);
            });
        }
    })
    .detach();
    AiReviewWiring { controller }
}

pub(crate) fn tab_reviews(hub: &Entity<AiReviewHub>, cx: &App) -> HashMap<DocumentId, TabReview> {
    let workspace = cx.global::<WorkspaceHandle>().0.read(cx);
    let hub = hub.read(cx);
    let review = |&document: &DocumentId| {
        let waiting = hub.waiting_in(document, cx);
        let by_child = hub.waiting_by_child(document, cx);
        (waiting > 0).then_some((document, TabReview { waiting, by_child }))
    };
    workspace
        .open_documents()
        .iter()
        .filter_map(review)
        .collect()
}

/// While `dock` shows its Original text panel, AI translations show there and not over the Grid.
pub(crate) fn follow_original_panel(dock: &Entity<DockWorkspace>, cx: &mut App) {
    let area = dock.read(cx).dock_area().clone();
    let floating = dock.read(cx).floating_host().clone();
    let weak = dock.downgrade();
    let follow = move |cx: &mut App| {
        let (Some(dock), Some(layer)) = (weak.upgrade(), InlineAiLayer::global(cx)) else {
            return;
        };
        let shown =
            is_translation_mode_on(cx) && dock.read(cx).is_panel_shown(ORIGINAL_PANEL_NAME, cx);
        layer.update(cx, |layer, cx| {
            layer.set_translation_shown_elsewhere(shown, cx);
        });
    };
    let (on_dock, on_area) = (follow.clone(), follow.clone());
    cx.observe(dock, move |_, cx| on_dock(cx)).detach();
    cx.observe(&area, move |_, cx| on_area(cx)).detach();
    cx.observe(&floating, move |_, cx| follow(cx)).detach();
}

fn follow_project(snapshot: &Arc<Mutex<Snapshot>>, controller: &InlineAiController, cx: &mut App) {
    if let Some(settings) = cx.try_global::<SettingsHandle>().map(|h| h.0.clone()) {
        let snapshot = Arc::clone(snapshot);
        cx.observe(&settings, move |_, cx| refresh_snapshot(&snapshot, cx))
            .detach();
    }
    if let Some(projects) = cx.try_global::<ProjectsHandle>().map(|h| h.0.clone()) {
        let snapshot = Arc::clone(snapshot);
        let controller = controller.clone();
        cx.subscribe(&projects, move |_, _: &ProjectChanged, cx| {
            refresh_snapshot(&snapshot, cx);
            controller.project_changed();
        })
        .detach();
    }
}

#[cfg(test)]
mod tests {
    use gpui::{AppContext as _, TestAppContext};
    use hikari_ai::features::AiFeaturePorts;
    use hikari_ass::load_ass;
    use hikari_settings::MemoryStorage;
    use hikari_shell::WorkspaceEntity;

    use super::*;

    const TRANSLATED: &[u8] = b"[Script Info]\nTLMode: Yes\n\n[Events]\n\
Format: Layer, Start, End, Style, Name, MarginL, MarginR, MarginV, Effect, Text\n\
Dialogue: 0,0:00:01.00,0:00:02.00,Default,,0,0,0,,Hello\n";

    #[gpui::test]
    fn translating_keeps_the_original_and_counts_to_the_daily_cap(cx: &mut TestAppContext) {
        let folder = std::env::temp_dir().join(format!("hikari-inline-{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&folder);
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
        let agent = || {
            AgentController::new(
                features.clone(),
                Arc::clone(&settings),
                Arc::new(NoWorkspace),
                Some(folder.clone()),
            )
        };
        let snapshot = Arc::new(Mutex::new(Snapshot::default()));
        let (requests, mut queued) = unbounded();
        let host = AppInlineHost {
            snapshot: Arc::clone(&snapshot),
            requests,
            agent: agent(),
        };
        cx.update(|cx| {
            cx.set_global(WorkspaceHandle(workspace.clone()));
            refresh_snapshot(&snapshot, cx);
        });
        let id = document.0;

        assert!(host.translation_mode(id));
        let line = host.document(id).unwrap().lines().next().unwrap().id;
        let edit = InlineLineEdit {
            line_id: line,
            text: None,
            translation: Some("Bonjour".to_owned()),
            unconfirmed: Some(true),
        };
        assert!(host.apply_edits(id, host.revision(id), "Translate", "Translate", &[edit]));
        let request = queued.try_recv().expect("the write is queued");
        cx.update(|cx| apply_request(request, &ReviewController::new(), cx));
        cx.read(|cx| {
            let session = workspace.read(cx).session(document, cx).expect("session");
            let line = session.document().line(line).expect("line");
            assert_eq!(
                (line.text.as_slice(), line.translation.as_slice()),
                (&b"Hello"[..], &b"Bonjour"[..])
            );
            assert!(line.unconfirmed);
        });

        assert!(host.spent_today() < host.daily_cap());
        host.spend(0.75);
        assert_eq!((host.spent_today(), host.daily_cap()), (0.75, 0.5));
        assert_eq!(
            agent().spent_today(),
            0.75,
            "it is still there after a restart"
        );
        std::fs::remove_dir_all(&folder).expect("clean up");
    }

    struct NoWorkspace;

    impl hikari_ai::agent_controller::AgentWorkspaceHost for NoWorkspace {}
}
