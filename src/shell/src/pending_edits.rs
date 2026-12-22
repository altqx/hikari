use gpui::App;

use crate::seams_adapters::WorkspaceHandle;

/// Brings edits that still wait to reach a document (the template editor's, the node effects')
/// into every open document. Call it before a check for unsaved documents, a script run or an
/// export with steps, outside any update of the workspace or of a document's session.
///
/// The Line editor's unfinished line is left as it is.
pub fn commit_pending_edits(cx: &mut App) {
    let Some(workspace) = cx.try_global::<WorkspaceHandle>().map(|w| w.0.clone()) else {
        return;
    };
    let workspace = workspace.read(cx);
    let sessions: Vec<_> = workspace
        .documents()
        .into_iter()
        .filter_map(|id| workspace.session_entity(id))
        .collect();
    for session in sessions {
        session.update(cx, |session, cx| session.commit_pending_edits(cx));
    }
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeSet;
    use std::sync::Arc;
    use std::sync::atomic::{AtomicUsize, Ordering};

    use gpui::{AppContext as _, TestAppContext};
    use hikari_document::Command;

    use crate::DocumentSessionEntity;

    #[gpui::test]
    fn a_command_elsewhere_keeps_the_unfinished_line_and_the_waiting_edits(
        cx: &mut TestAppContext,
    ) {
        let session = cx.new(|_| DocumentSessionEntity::new_empty_ass());
        let flushed = Arc::new(AtomicUsize::new(0));
        session.update(cx, |session, cx| {
            let count = Arc::clone(&flushed);
            session.add_before_history_move_hook(Arc::new(move |_, _| {
                count.fetch_add(1, Ordering::Relaxed);
            }));
            let line = session.document().lines().next().expect("a line").id;
            session.update_session(cx, |s| {
                assert!(s.edit_draft_text(line, b"unfinished".to_vec()));
            });

            let revision = session.session().revision();
            let command = Command::new("Elsewhere", revision, BTreeSet::new(), false, |_| true);
            assert_eq!(session.run(command, cx), Ok(()));
            assert_eq!(session.draft_line(), Some(line));
            assert_eq!(flushed.load(Ordering::Relaxed), 0);

            session.commit_pending_edits(cx);
            assert_eq!(session.draft_line(), Some(line));
            assert_eq!(flushed.load(Ordering::Relaxed), 1);

            assert!(session.undo(cx));
            assert_eq!(session.draft_line(), None);
            assert_eq!(flushed.load(Ordering::Relaxed), 2);
        });
    }
}
