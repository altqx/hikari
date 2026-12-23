use gpui::{App, AppContext, Context, Entity, EventEmitter, Global};
use hikari_document::DocumentId;
use hikari_hss_session::GeneratedView;
use std::collections::HashMap;

/// `document` has other generated Lines, or their state changed.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct GeneratedLinesChanged {
    pub document: DocumentId,
}

/// The generated Lines of every open `.hss`. Subscribe to it for [`GeneratedLinesChanged`].
#[derive(Default)]
pub struct GeneratedLinesStore {
    views: HashMap<DocumentId, GeneratedView>,
}

struct GeneratedLinesGlobal(Entity<GeneratedLinesStore>);

impl Global for GeneratedLinesGlobal {}

impl EventEmitter<GeneratedLinesChanged> for GeneratedLinesStore {}

impl GeneratedLinesStore {
    pub fn global(cx: &mut App) -> Entity<Self> {
        if let Some(store) = cx.try_global::<GeneratedLinesGlobal>() {
            return store.0.clone();
        }
        let store = cx.new(|_| Self::default());
        cx.set_global(GeneratedLinesGlobal(store.clone()));
        store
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
            None => self.views.remove(&document),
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
