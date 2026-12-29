use crate::ai_review::AiReview;
use hikari_document::{ContentId, DocumentId, DocumentSession, SubtitleDocument};
use std::sync::{Arc, Mutex, Weak};

type Listener = dyn Fn() + Send + Sync;

/// Subscription guard that keeps a [`ReviewController`] listener registered until dropped.
pub struct ReviewSubscription {
    _listener: Arc<Listener>,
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

    pub fn waiting(&self, document: DocumentId, session: &DocumentSession) -> usize {
        let review = self.review.lock().unwrap_or_else(|e| e.into_inner());
        review.pending(document, session).len()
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
