use std::collections::{BTreeSet, HashMap};
use std::sync::{Arc, Mutex};

use futures::channel::mpsc::{UnboundedSender, unbounded};
use gpui::{App, BorrowAppContext as _};
use hikari_ai::features::{AiFeatures, AiSettingsStore};
use hikari_ai::inline_controller::{InlineAiController, InlineDocumentHost, InlineLineEdit};
use hikari_ai::review_controller::ReviewController;
use hikari_ai_ui::{AiReviewHub, InlineAiLayer, ReviewHubChanged, ReviewPanelRegistration};
use hikari_document::{Command, DocumentId, LineId, SharedLine, SubtitleDocument};
use hikari_shell::{PanelRegistrationStore, StatusBarHandle, WorkspaceHandle};

pub const INLINE_CALLER_ID: &str = "ai:inline";
const INLINE_CALLER_LABEL: &str = "AI";

#[derive(Clone, Default)]
struct DocSnapshot {
    document: Option<SubtitleDocument>,
    active: Option<LineId>,
    selected: Vec<LineId>,
    revision: i64,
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
}

/// The inline controller's view of the workspace: a snapshot refreshed on the main thread, and
/// writes queued back to it, because the controller calls in from request threads.
struct AppInlineHost {
    snapshot: Arc<Mutex<Snapshot>>,
    requests: UnboundedSender<HostRequest>,
}

impl AppInlineHost {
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

    fn translation_mode(&self, _doc_id: u64) -> bool {
        false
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
        HostRequest::Select { document, line } => {
            if let Some(session) = workspace.read(cx).session_entity(DocumentId(document)) {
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
    review: Arc<ReviewController>,
}

impl AiReviewWiring {
    pub fn review(&self) -> Arc<ReviewController> {
        Arc::clone(&self.review)
    }

    pub fn inline(&self) -> &InlineAiController {
        &self.controller
    }

    pub fn has_last_inline(&self) -> Arc<dyn Fn() -> bool + Send + Sync> {
        let controller = self.controller.clone();
        Arc::new(move || controller.on() && controller.ready().any && controller.last().is_some())
    }
}

/// Creates the review, the Review panel, the inline AI controller and its window layer, and
/// keeps the inline host's snapshot current while applying its queued writes.
pub fn install_ai_review(
    features: AiFeatures,
    settings: Arc<Mutex<AiSettingsStore>>,
    cx: &mut App,
) -> AiReviewWiring {
    let review = Arc::new(ReviewController::new());
    let hub = AiReviewHub::install(Arc::clone(&review), features.clone(), cx);
    let snapshot = Arc::new(Mutex::new(Snapshot::default()));
    refresh_snapshot(&snapshot, cx);
    let (tx, rx) = unbounded::<HostRequest>();
    let host = Arc::new(AppInlineHost {
        snapshot: Arc::clone(&snapshot),
        requests: tx,
    });
    let controller = InlineAiController::new(features, settings, host);
    InlineAiLayer::install(controller.clone(), cx);
    cx.update_global::<PanelRegistrationStore, _>(|panels, _| {
        panels.register(ReviewPanelRegistration);
    });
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
    let applied = Arc::clone(&review);
    cx.spawn(async move |cx| {
        use futures::StreamExt as _;
        let mut rx = rx;
        while let Some(request) = rx.next().await {
            cx.update(|cx| {
                apply_request(request, &applied, cx);
                refresh_snapshot(&snapshot, cx);
            });
        }
    })
    .detach();
    AiReviewWiring { controller, review }
}
