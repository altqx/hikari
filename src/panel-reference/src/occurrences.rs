use gpui::App;
use hikari_document::DocumentId;
use hikari_shell::WorkspaceEntity;
use hikari_tools::reference_navigation::{Occurrence, seek_occurrences};

/// One "Also in" row of the reference context menu: the same line found in another open document.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AlsoInRow {
    pub document: DocumentId,
    pub occurrence: Occurrence,
    pub title: Option<String>,
    pub checked: bool,
}

/// The document's file name, or `None` while it was never saved.
pub fn file_title(workspace: &WorkspaceEntity, id: DocumentId) -> Option<String> {
    workspace
        .destination(id)
        .and_then(|path| path.file_name())
        .map(|name| name.to_string_lossy().into_owned())
}

/// qt-final's referenceOccurrences: every document but the reference, searched for the reference's active line.
pub fn also_in(workspace: &WorkspaceEntity, cx: &App) -> Vec<AlsoInRow> {
    let Some(reference) = workspace.reference() else {
        return Vec::new();
    };
    let Some(session) = workspace.session(reference, cx) else {
        return Vec::new();
    };
    let Some(clicked) = session
        .selection()
        .active
        .and_then(|line| session.document().line(line))
    else {
        return Vec::new();
    };
    let target = workspace.active_document();
    let mut rows = Vec::new();
    for id in workspace.documents() {
        if id == reference {
            continue;
        }
        let Some(other) = workspace.session(id, cx) else {
            continue;
        };
        let document = other.document();
        let active = other.selection().active;
        let title = file_title(workspace, id);
        for occurrence in seek_occurrences(document, session.document(), clicked) {
            if occurrence.length == 0 {
                continue;
            }
            let checked = target == Some(id)
                && active.is_some()
                && document.lines().nth(occurrence.row).map(|line| line.id) == active;
            rows.push(AlsoInRow {
                document: id,
                occurrence,
                title: title.clone(),
                checked,
            });
        }
    }
    rows
}
