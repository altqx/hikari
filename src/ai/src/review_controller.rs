use crate::ai_review::{AiReview, ReviewTarget};
use hikari_document::{CommandRefusal, ContentId, DocumentId, DocumentSession, SubtitleDocument};
use std::collections::HashMap;
use std::sync::{Arc, Mutex, Weak};

type Listener = dyn Fn() + Send + Sync;

/// Subscription guard that keeps a [`ReviewController`] listener registered until dropped.
pub struct ReviewSubscription {
    _listener: Arc<Listener>,
}

/// Summary of one recorded change inside a review turn.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewChangeSummary {
    pub change: u64,
    pub caller: String,
    pub name: String,
    pub waiting: usize,
    pub total: usize,
}

/// Summary of one review turn for a document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ReviewTurnSummary {
    pub turn: u64,
    pub number: usize,
    pub caller: String,
    pub label: String,
    pub changes: Vec<ReviewChangeSummary>,
}

/// L0 view-model controller over [`AiReview`] with weak-referenced change listeners.
pub struct ReviewController {
    review: Mutex<AiReview>,
    current_listeners: Mutex<Vec<Weak<Listener>>>,
    review_listeners: Mutex<Vec<Weak<Listener>>>,
}

impl Default for ReviewController {
    fn default() -> Self {
        Self::new()
    }
}

impl ReviewController {
    pub fn new() -> Self {
        Self {
            review: Mutex::new(AiReview::new()),
            current_listeners: Mutex::new(Vec::new()),
            review_listeners: Mutex::new(Vec::new()),
        }
    }

    pub fn subscribe_current_changed(
        &self,
        callback: impl Fn() + Send + Sync + 'static,
    ) -> ReviewSubscription {
        register_listener(&self.current_listeners, callback)
    }

    pub fn subscribe_review_changed(
        &self,
        callback: impl Fn() + Send + Sync + 'static,
    ) -> ReviewSubscription {
        register_listener(&self.review_listeners, callback)
    }

    pub fn notify_current_changed(&self) {
        fire_listeners(&self.current_listeners);
    }

    #[allow(clippy::too_many_arguments)]
    pub fn record(
        &self,
        document: DocumentId,
        caller_id: &str,
        caller_label: &str,
        name: &str,
        before: &SubtitleDocument,
        previous_step: ContentId,
        session: &DocumentSession,
    ) -> Option<u64> {
        let recorded = {
            let mut review = self.review.lock().unwrap_or_else(|e| e.into_inner());
            let before_count = review.changes(document).len();
            review.record(
                document,
                caller_id,
                caller_label,
                name,
                before,
                previous_step,
                session,
            );
            let changes = review.changes(document);
            (changes.len() > before_count)
                .then(|| changes.last().map(|c| c.id))
                .flatten()
        };
        if recorded.is_some() {
            fire_listeners(&self.review_listeners);
            fire_listeners(&self.current_listeners);
        }
        recorded
    }

    pub fn waiting(&self, document: DocumentId, current: &SubtitleDocument) -> usize {
        let review = self.review.lock().unwrap_or_else(|e| e.into_inner());
        review.pending(document, current).len()
    }

    pub fn turns(
        &self,
        document: DocumentId,
        current: &SubtitleDocument,
    ) -> Vec<ReviewTurnSummary> {
        let review = self.review.lock().unwrap_or_else(|e| e.into_inner());
        let mut waiting_by_change: HashMap<u64, usize> = HashMap::new();
        for pending in review.pending(document, current) {
            *waiting_by_change.entry(pending.change).or_insert(0) += 1;
        }

        let mut turns: Vec<ReviewTurnSummary> = Vec::new();
        let mut index_by_turn: HashMap<u64, usize> = HashMap::new();
        for change in review.changes(document) {
            let summary = ReviewChangeSummary {
                change: change.id,
                caller: change.caller.clone(),
                name: change.name.clone(),
                waiting: waiting_by_change.get(&change.id).copied().unwrap_or(0),
                total: change.items.len(),
            };
            if let Some(&idx) = index_by_turn.get(&change.turn) {
                turns[idx].changes.push(summary);
            } else {
                let (number, caller, label) = review
                    .turn(change.turn)
                    .map(|t| (t.number, t.caller.clone(), t.label.clone()))
                    .unwrap_or_else(|| (turns.len() + 1, change.caller.clone(), String::new()));
                let idx = turns.len();
                index_by_turn.insert(change.turn, idx);
                turns.push(ReviewTurnSummary {
                    turn: change.turn,
                    number,
                    caller,
                    label,
                    changes: vec![summary],
                });
            }
        }
        turns
    }

    pub fn keep(
        &self,
        document: DocumentId,
        current: &SubtitleDocument,
        change: Option<u64>,
        item: Option<usize>,
    ) {
        {
            let mut review = self.review.lock().unwrap_or_else(|e| e.into_inner());
            review.keep(
                document,
                current,
                ReviewTarget {
                    change,
                    item,
                    line: None,
                },
            );
        }
        fire_listeners(&self.review_listeners);
    }

    pub fn undo(
        &self,
        document: DocumentId,
        session: &mut DocumentSession,
        change: Option<u64>,
        item: Option<usize>,
        force: bool,
    ) -> Result<bool, CommandRefusal> {
        let undone = {
            let mut review = self.review.lock().unwrap_or_else(|e| e.into_inner());
            review.undo(
                document,
                session,
                ReviewTarget {
                    change,
                    item,
                    line: None,
                },
                force,
            )?
        };
        if undone {
            fire_listeners(&self.review_listeners);
            fire_listeners(&self.current_listeners);
        }
        Ok(undone)
    }

    pub fn forget(&self, document: DocumentId) {
        {
            let mut review = self.review.lock().unwrap_or_else(|e| e.into_inner());
            review.forget(document);
        }
        fire_listeners(&self.review_listeners);
    }

    pub fn with_review<R>(&self, f: impl FnOnce(&AiReview) -> R) -> R {
        let review = self.review.lock().unwrap_or_else(|e| e.into_inner());
        f(&review)
    }

    pub fn with_review_mut<R>(&self, f: impl FnOnce(&mut AiReview) -> R) -> R {
        let mut review = self.review.lock().unwrap_or_else(|e| e.into_inner());
        f(&mut review)
    }
}

fn register_listener(
    slot: &Mutex<Vec<Weak<Listener>>>,
    callback: impl Fn() + Send + Sync + 'static,
) -> ReviewSubscription {
    let listener: Arc<Listener> = Arc::new(callback);
    let mut guard = slot.lock().unwrap_or_else(|e| e.into_inner());
    guard.retain(|w| w.strong_count() > 0);
    guard.push(Arc::downgrade(&listener));
    ReviewSubscription {
        _listener: listener,
    }
}

fn fire_listeners(slot: &Mutex<Vec<Weak<Listener>>>) {
    let live: Vec<Arc<Listener>> = {
        let mut guard = slot.lock().unwrap_or_else(|e| e.into_inner());
        let mut out = Vec::with_capacity(guard.len());
        guard.retain(|w| {
            if let Some(cb) = w.upgrade() {
                out.push(cb);
                true
            } else {
                false
            }
        });
        out
    };
    for callback in live {
        callback();
    }
}
