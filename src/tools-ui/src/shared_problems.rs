use std::sync::{Arc, Mutex, PoisonError};

use gpui::{App, AppContext as _, Context, Entity, EventEmitter, Global};
use hikari_document::DocumentId;
use hikari_tools::problems::Problems;

/// Emitted when `document`'s problems from `sources` changed. Closing a Document emits nothing.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct SharedProblemsChanged {
    pub document: DocumentId,
    pub sources: Vec<String>,
}

type Changes = Arc<Mutex<Vec<SharedProblemsChanged>>>;

/// The app's problems, shared by the Hikari API, the Problems panel and the Grid.
pub struct SharedProblems {
    problems: Problems,
    changes: Changes,
}

impl EventEmitter<SharedProblemsChanged> for SharedProblems {}

struct SharedProblemsHandle(Entity<SharedProblems>);

impl Global for SharedProblemsHandle {}

/// The app's one [`SharedProblems`], created on first use.
pub fn shared_problems(cx: &mut App) -> Entity<SharedProblems> {
    if let Some(handle) = cx.try_global::<SharedProblemsHandle>() {
        return handle.0.clone();
    }
    let store = cx.new(|_| SharedProblems::new());
    cx.set_global(SharedProblemsHandle(store.clone()));
    store
}

impl SharedProblems {
    fn new() -> Self {
        let changes = Changes::default();
        let mut problems = Problems::new();
        let noted = Arc::clone(&changes);
        problems.set_observer(move |document, sources| {
            noted
                .lock()
                .unwrap_or_else(PoisonError::into_inner)
                .push(SharedProblemsChanged {
                    document: DocumentId(document),
                    sources,
                });
        });
        Self { problems, changes }
    }

    pub fn problems(&self) -> &Problems {
        &self.problems
    }

    pub fn update<R>(
        &mut self,
        cx: &mut Context<Self>,
        f: impl FnOnce(&mut Problems, &mut Context<Self>) -> R,
    ) -> R {
        let out = f(&mut self.problems, cx);
        self.announce(cx);
        out
    }

    /// Moves the problems out for an API call, until [`Self::give_back`].
    pub fn take(&mut self) -> Problems {
        std::mem::take(&mut self.problems)
    }

    pub fn give_back(&mut self, problems: Problems, cx: &mut Context<Self>) {
        self.problems = problems;
        self.announce(cx);
    }

    fn announce(&mut self, cx: &mut Context<Self>) {
        let changes =
            std::mem::take(&mut *self.changes.lock().unwrap_or_else(PoisonError::into_inner));
        for change in changes {
            cx.emit(change);
        }
    }
}
