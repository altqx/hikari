use futures::channel::oneshot;
use gpui::{App, Global};
use hikari_document::DocumentId;

use crate::seams_adapters::WorkspaceHandle;

pub type SaveAnswer = Box<dyn FnOnce(bool, &mut App)>;
pub type SaveDocument = fn(DocumentId, SaveAnswer, &mut App);

struct SaveHandler(SaveDocument);

impl Global for SaveHandler {}

/// Sets what [`save_document_then`] saves with.
pub fn set_save_document(save: SaveDocument, cx: &mut App) {
    cx.set_global(SaveHandler(save));
}

/// Saves `document` like File > Save, asking what Save asks, and then calls `done` exactly once.
///
/// `done` gets `true` when the file was written and the document has no newer changes, and `false`
/// when the user cancelled, the write failed or the document closed. It never runs before this
/// function returns.
pub fn save_document_then(
    document: DocumentId,
    done: impl FnOnce(bool, &mut App) + 'static,
    cx: &mut App,
) {
    let (answer, answered) = oneshot::channel();
    cx.spawn(async move |cx| {
        let written = answered.await.unwrap_or(false);
        cx.update(|cx| {
            let saved = written && is_saved(document, cx);
            done(saved, cx);
        })
    })
    .detach();
    if let Some(save) = cx.try_global::<SaveHandler>().map(|handler| handler.0) {
        let answer = Box::new(move |written, _: &mut App| {
            let _ = answer.send(written);
        });
        save(document, answer, cx);
    }
}

fn is_saved(document: DocumentId, cx: &App) -> bool {
    cx.try_global::<WorkspaceHandle>()
        .and_then(|workspace| workspace.0.read(cx).session(document, cx))
        .is_some_and(|session| !session.is_dirty())
}
