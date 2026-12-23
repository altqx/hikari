use gpui::{App, AppContext, Context, Entity, EventEmitter, Global};
use hikari_document::DocumentId;
use hikari_hss::HssId;
use hikari_hss_session::{GeneratedView, SlowSource};
use std::collections::{BTreeMap, HashMap};
use std::sync::Arc;

/// Shows a quicker way for a slow source in the picture, before anything is changed. Arguments:
/// `line`, the source's id in the Document, and `way`, its place in [`SlowSource::ways`].
pub const TRY_QUICKER_LINES: &str = "hss.slow_lines.try";
/// Takes the warning off a source for good. Argument: `line`.
pub const IGNORE_SLOW_LINES: &str = "hss.slow_lines.ignore";

pub type SlowSources = BTreeMap<HssId, SlowSource>;

/// Other sources of `document` are slow to play, or there are other ways to make one quicker.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SlowLinesChanged {
    pub document: DocumentId,
}

/// The picture of `document` starts or ends to show a change that isn't made yet.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct TriedLinesChanged {
    pub document: DocumentId,
}

#[derive(Default)]
pub struct SlowLinesStore {
    slow: HashMap<DocumentId, Arc<SlowSources>>,
    tried: HashMap<DocumentId, GeneratedView>,
}

struct SlowLinesGlobal(Entity<SlowLinesStore>);

impl Global for SlowLinesGlobal {}

impl EventEmitter<SlowLinesChanged> for SlowLinesStore {}

impl EventEmitter<TriedLinesChanged> for SlowLinesStore {}

impl SlowLinesStore {
    pub fn global(cx: &mut App) -> Entity<Self> {
        if let Some(store) = cx.try_global::<SlowLinesGlobal>() {
            return store.0.clone();
        }
        let store = cx.new(|_| Self::default());
        cx.set_global(SlowLinesGlobal(store.clone()));
        store
    }

    pub fn set(&mut self, document: DocumentId, slow: SlowSources, cx: &mut Context<Self>) {
        let before = self.slow.get(&document);
        if before.map_or(slow.is_empty(), |before| **before == slow) {
            return;
        }
        if slow.is_empty() {
            self.slow.remove(&document);
        } else {
            self.slow.insert(document, Arc::new(slow));
        }
        cx.emit(SlowLinesChanged { document });
        cx.notify();
    }

    /// Shows `view` in the picture instead of the document's generated Lines, until `None`.
    pub fn try_lines(
        &mut self,
        document: DocumentId,
        view: Option<GeneratedView>,
        cx: &mut Context<Self>,
    ) {
        let is_shown = view.is_some();
        let before = match view {
            Some(view) => self.tried.insert(document, view),
            None => self.tried.remove(&document),
        };
        if is_shown || before.is_some() {
            cx.emit(TriedLinesChanged { document });
            cx.notify();
        }
    }
}

/// The sources that alone make the video miss frames, as measured, without those the user told to
/// leave out. They stay while Lines are being made again. Cheap to clone and keep.
pub fn slow_sources(document: DocumentId, cx: &App) -> Arc<SlowSources> {
    let store = cx.try_global::<SlowLinesGlobal>();
    let slow = store.and_then(|store| store.0.read(cx).slow.get(&document));
    slow.cloned().unwrap_or_default()
}

/// The generated Lines of a change that is only shown in the picture so far.
pub fn tried_lines(document: DocumentId, cx: &App) -> Option<GeneratedView> {
    let store = cx.try_global::<SlowLinesGlobal>()?;
    store.0.read(cx).tried.get(&document).cloned()
}
