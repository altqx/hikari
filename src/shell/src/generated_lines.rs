use gpui::{App, AppContext, Context, Entity, EventEmitter, Global};
use hikari_document::DocumentId;
use hikari_hss_session::{GeneratedLines, GeneratedView, SourceState};
use std::collections::{HashMap, HashSet};

use crate::WorkspaceHandle;

/// Switches the active tab between its generated Lines and the Lines they are made from. It is
/// checked while they show, and disabled when no block makes Lines.
pub const SHOW_GENERATED_LINES: &str = "GLOBAL_SHOW_GENERATED_LINES";

/// `document` has other generated Lines, their state changed, or its tab now shows or hides them.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GeneratedLinesChanged {
    pub document: DocumentId,
}

/// The generated Lines of `document` are those of its `revision`. It comes after every edit that
/// isn't followed at once by another, also when the Lines stay the same.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GeneratedLinesReady {
    pub document: DocumentId,
    pub revision: u64,
}

/// The generated Lines of every open `.hss`. Subscribe to it for [`GeneratedLinesChanged`].
#[derive(Default)]
pub struct GeneratedLinesStore {
    views: HashMap<DocumentId, GeneratedView>,
    made_from: HashMap<DocumentId, u64>,
    switched_off: HashSet<DocumentId>,
}

struct GeneratedLinesGlobal(Entity<GeneratedLinesStore>);

impl Global for GeneratedLinesGlobal {}

impl EventEmitter<GeneratedLinesChanged> for GeneratedLinesStore {}

impl EventEmitter<GeneratedLinesReady> for GeneratedLinesStore {}

impl GeneratedLinesStore {
    pub fn global(cx: &mut App) -> Entity<Self> {
        if let Some(store) = cx.try_global::<GeneratedLinesGlobal>() {
            return store.0.clone();
        }
        let store = cx.new(|_| Self::default());
        cx.set_global(GeneratedLinesGlobal(store.clone()));
        store
    }

    /// Gives the document the `view` that was made from it at `revision`.
    pub fn finish(
        &mut self,
        document: DocumentId,
        view: GeneratedView,
        revision: u64,
        cx: &mut Context<Self>,
    ) {
        self.made_from.insert(document, revision);
        self.set(document, Some(view), cx);
        cx.emit(GeneratedLinesReady { document, revision });
    }

    /// Switches the document's tab between its generated Lines and the Lines they are made from.
    pub fn set_shown(&mut self, document: DocumentId, shown: bool, cx: &mut Context<Self>) {
        let changed = match shown {
            true => self.switched_off.remove(&document),
            false => self.switched_off.insert(document),
        };
        if changed {
            cx.emit(GeneratedLinesChanged { document });
            cx.notify();
        }
    }

    pub fn close(&mut self, document: DocumentId, cx: &mut Context<Self>) {
        self.set(document, None, cx);
        self.switched_off.remove(&document);
    }

    /// `None` takes the document's generated Lines away.
    pub fn set(
        &mut self,
        document: DocumentId,
        view: Option<GeneratedView>,
        cx: &mut Context<Self>,
    ) {
        if self.views.get(&document) == view.as_ref() {
            return;
        }
        match view {
            Some(view) => self.views.insert(document, view),
            None => {
                self.made_from.remove(&document);
                self.views.remove(&document)
            }
        };
        cx.emit(GeneratedLinesChanged { document });
        cx.notify();
    }
}

/// `None` when no block of the document makes Lines. Cheap to clone and keep.
pub fn generated_lines(document: DocumentId, cx: &App) -> Option<GeneratedView> {
    let store = cx.try_global::<GeneratedLinesGlobal>()?;
    store.0.read(cx).views.get(&document).cloned()
}

/// The Lines of every source that are ready for the document as it is now, also of a source that
/// made none. A source that is being made or that failed isn't in it. Empty until
/// [`GeneratedLinesReady`] comes for the document's revision.
pub fn ready_generated_lines(document: DocumentId, cx: &App) -> GeneratedLines {
    let ready = || {
        let store = cx.try_global::<GeneratedLinesGlobal>()?.0.read(cx);
        let workspace = cx.try_global::<WorkspaceHandle>()?.0.read(cx);
        let revision = workspace.session(document, cx)?.revision();
        if store.made_from.get(&document) != Some(&revision) {
            return None;
        }
        let view = store.views.get(&document)?;
        let ready = view.sources.iter();
        let ready = ready.filter(|(_, state)| **state == SourceState::Ready);
        let lines = ready.filter_map(|(id, _)| Some((id.clone(), view.lines.get(id)?.clone())));
        Some(lines.collect())
    };
    ready().unwrap_or_default()
}

/// Whether the document's tab shows generated Lines, in the picture and the Grid. On until the user
/// switches it off, also in a document without any.
pub fn shows_generated_lines(document: DocumentId, cx: &App) -> bool {
    cx.try_global::<GeneratedLinesGlobal>()
        .is_none_or(|store| !store.0.read(cx).switched_off.contains(&document))
}
