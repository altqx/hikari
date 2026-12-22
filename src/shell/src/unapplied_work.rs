use std::rc::Rc;

use gpui::{App, Global};
use hikari_document::DocumentId;

/// Work a dialog holds for a document until the user applies it, such as the Kanji timer's timing.
///
/// Closing the document asks about it like an unsaved edit. Save applies and writes it, Don't save
/// drops it, and Cancel leaves it alone. A plain Save or Save all doesn't touch it.
pub trait UnappliedWork: 'static {
    fn has_pending(&self, document: DocumentId, cx: &App) -> bool;

    /// Puts the work into the document. `false` stops the close, like a failed save.
    fn apply(&self, document: DocumentId, cx: &mut App) -> bool;

    fn discard(&self, document: DocumentId, cx: &mut App);
}

#[derive(Default)]
struct Sources(Vec<Rc<dyn UnappliedWork>>);

impl Global for Sources {}

pub fn register_unapplied_work(source: impl UnappliedWork, cx: &mut App) {
    cx.default_global::<Sources>().0.push(Rc::new(source));
}

fn pending(document: DocumentId, cx: &App) -> Vec<Rc<dyn UnappliedWork>> {
    cx.try_global::<Sources>()
        .into_iter()
        .flat_map(|sources| &sources.0)
        .filter(|source| source.has_pending(document, cx))
        .cloned()
        .collect()
}

pub fn has_unapplied_work(document: DocumentId, cx: &App) -> bool {
    !pending(document, cx).is_empty()
}

pub fn apply_unapplied_work(document: DocumentId, cx: &mut App) -> bool {
    pending(document, cx)
        .into_iter()
        .all(|source| source.apply(document, cx))
}

pub fn discard_unapplied_work(document: DocumentId, cx: &mut App) {
    for source in pending(document, cx) {
        source.discard(document, cx);
    }
}
