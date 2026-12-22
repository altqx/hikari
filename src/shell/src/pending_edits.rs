use gpui::App;

use crate::seams_adapters::WorkspaceHandle;

/// Brings edits that still wait to reach a document into it, so a check for unsaved documents sees
/// them. Call it before every such check.
///
/// A document that already counts as unsaved is left alone: saving it commits its edits, and an
/// unfinished line stays unfinished when the user cancels the close.
pub fn commit_pending_edits(cx: &mut App) {
    let Some(workspace) = cx.try_global::<WorkspaceHandle>().map(|w| w.0.clone()) else {
        return;
    };
    let workspace = workspace.read(cx);
    let sessions: Vec<_> = workspace
        .documents()
        .into_iter()
        .filter_map(|id| workspace.session_entity(id))
        .filter(|session| !session.read(cx).is_dirty())
        .collect();
    for session in sessions {
        session.update(cx, |session, cx| session.commit_pending_edits(cx));
    }
}
