use gpui::{App, AppContext, Context, Entity, EventEmitter, Global};
use hikari_document::DocumentId;
use hikari_hss::HssId;
use hikari_hss_session::{GeneratedLines, GeneratedView, SourceState};
use std::collections::{BTreeSet, HashMap, HashSet};
use std::sync::Arc;

use crate::WorkspaceHandle;

/// Switches the active tab between its generated Lines and the Lines they are made from. It is
/// checked while they show, and disabled when no block makes Lines.
pub const SHOW_GENERATED_LINES: &str = "GLOBAL_SHOW_GENERATED_LINES";

/// Turns the generated Lines of one source off in the picture, or on again. Its arguments are
/// `line`, the id of the source's Line, and `only`, which turns off those of all other sources.
pub const TOGGLE_GENERATED_IN_PICTURE: &str = "hss.generated.toggle_in_picture";

/// Selects the source of the generated Line at `x` and `y` of the picture, both from 0 to 1, at `ms`.
pub const SELECT_GENERATED_AT: &str = "hss.generated.select_at";

/// `document` has other generated Lines, their state changed, or its tab now shows or hides some.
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
    unseen: HashMap<DocumentId, UnseenSources>,
    compared: Option<DocumentId>,
}

/// The sources whose generated Lines a tab leaves out of the picture. It shows their own Lines.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum UnseenSources {
    These(BTreeSet<HssId>),
    AllBut(HssId),
}

impl Default for UnseenSources {
    fn default() -> Self {
        Self::These(BTreeSet::new())
    }
}

impl UnseenSources {
    fn of(&self, view: &GeneratedView) -> BTreeSet<HssId> {
        match self {
            Self::These(sources) => sources.clone(),
            Self::AllBut(only) => {
                let sources = view.sources.keys();
                sources.filter(|source| *source != only).cloned().collect()
            }
        }
    }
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

    /// Turns the generated Lines of `source` off in the picture, or on again.
    pub fn toggle_in_picture(
        &mut self,
        document: DocumentId,
        source: &HssId,
        cx: &mut Context<Self>,
    ) {
        let Some(view) = self.views.get(&document) else {
            return;
        };
        let mut unseen = self.unseen.get(&document).cloned().unwrap_or_default();
        let mut sources = unseen.of(view);
        if !sources.remove(source) {
            sources.insert(source.clone());
        }
        unseen = UnseenSources::These(sources);
        self.set_unseen(document, unseen, cx);
    }

    /// Shows only the generated Lines of `source` in the picture, or those of all again.
    pub fn toggle_only_in_picture(
        &mut self,
        document: DocumentId,
        source: &HssId,
        cx: &mut Context<Self>,
    ) {
        let only = UnseenSources::AllBut(source.clone());
        let unseen = match self.unseen.get(&document) == Some(&only) {
            true => UnseenSources::default(),
            false => only,
        };
        self.set_unseen(document, unseen, cx);
    }

    pub fn set_unseen(
        &mut self,
        document: DocumentId,
        unseen: UnseenSources,
        cx: &mut Context<Self>,
    ) {
        let before = self.unseen.get(&document).cloned().unwrap_or_default();
        if before == unseen {
            return;
        }
        self.unseen.insert(document, unseen);
        cx.emit(GeneratedLinesChanged { document });
        cx.notify();
    }

    /// While `document` is compared, its picture shows what the switch has turned off.
    pub fn compare(&mut self, compared: Option<DocumentId>, cx: &mut Context<Self>) {
        let before = std::mem::replace(&mut self.compared, compared);
        if before == compared {
            return;
        }
        for document in before.into_iter().chain(compared) {
            cx.emit(GeneratedLinesChanged { document });
        }
        cx.notify();
    }

    pub fn close(&mut self, document: DocumentId, cx: &mut Context<Self>) {
        self.set(document, None, cx);
        self.switched_off.remove(&document);
        self.unseen.remove(&document);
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
    if !generated_lines_are_ready(document, cx) {
        return GeneratedLines::default();
    }
    let view = generated_lines(document, cx).unwrap_or_default();
    let ready = view.sources.iter();
    let ready = ready.filter(|(_, state)| **state == SourceState::Ready);
    let lines = ready.filter_map(|(id, _)| Some((id.clone(), view.lines.get(id)?.clone())));
    lines.collect()
}

/// Whether the last finished run was for the document as it is now.
pub fn generated_lines_are_ready(document: DocumentId, cx: &App) -> bool {
    let store = cx.try_global::<GeneratedLinesGlobal>();
    let made_from = store.and_then(|store| store.0.read(cx).made_from.get(&document).copied());
    let workspace = cx.try_global::<WorkspaceHandle>();
    let session = workspace.and_then(|workspace| workspace.0.read(cx).session(document, cx));
    made_from.is_some() && made_from == session.map(|session| session.revision())
}

/// As [`generated_lines`], for a change that keeps them, such as Bake: Lines made before the last
/// edit count as being made, as they do in [`ready_generated_lines`].
pub fn generated_lines_to_keep(document: DocumentId, cx: &App) -> Option<GeneratedView> {
    let mut view = generated_lines(document, cx)?;
    if !generated_lines_are_ready(document, cx) {
        let sources = view.sources.iter().map(|(id, state)| match state {
            SourceState::Ready => (id.clone(), SourceState::Making { expected: None }),
            state => (id.clone(), state.clone()),
        });
        view.sources = Arc::new(sources.collect());
    }
    Some(view)
}

/// Whether the document's tab shows generated Lines, in the picture and the Grid. On until the user
/// switches it off, also in a document without any.
pub fn shows_generated_lines(document: DocumentId, cx: &App) -> bool {
    cx.try_global::<GeneratedLinesGlobal>()
        .is_none_or(|store| !store.0.read(cx).switched_off.contains(&document))
}

/// As [`shows_generated_lines`], for the picture: the other view while the user compares them.
pub fn picture_shows_generated_lines(document: DocumentId, cx: &App) -> bool {
    let store = cx.try_global::<GeneratedLinesGlobal>();
    let is_compared = store.is_some_and(|store| store.0.read(cx).compared == Some(document));
    shows_generated_lines(document, cx) != is_compared
}

/// The sources whose generated Lines the tab leaves out of the picture while it shows the others.
pub fn unseen_generated_sources(document: DocumentId, cx: &App) -> BTreeSet<HssId> {
    let unseen = || {
        let store = cx.try_global::<GeneratedLinesGlobal>()?.0.read(cx);
        let view = store.views.get(&document)?;
        Some(store.unseen.get(&document)?.of(view))
    };
    unseen().unwrap_or_default()
}

/// As the tab remembers it, for [`GeneratedLinesStore::set_unseen`].
pub fn remembered_unseen_sources(document: DocumentId, cx: &App) -> UnseenSources {
    cx.try_global::<GeneratedLinesGlobal>()
        .and_then(|store| store.0.read(cx).unseen.get(&document).cloned())
        .unwrap_or_default()
}
