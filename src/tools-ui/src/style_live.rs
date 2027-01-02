use gpui::{App, Context, Entity};
use hikari_shell::{DocumentSessionEntity, StyleDraft, StyleDrafts, WorkspaceHandle, style_drafts};
use hikari_tools::style_manager::copy_style_changes;

use crate::style_manager_panel::StyleManagerView;
use crate::style_manager_window::fields_without_a_number;

impl StyleManagerView {
    pub(crate) fn publish_drafts(&mut self, cx: &mut Context<Self>) {
        let drafts = self
            .document
            .filter(|&id| self.workspace.read(cx).active_document() == Some(id))
            .map(|id| (id, self.style_drafts()))
            .filter(|(_, drafts)| !drafts.is_empty());
        let editor = cx.entity_id();
        StyleDrafts::global(cx).update(cx, |all, cx| all.publish(editor, drafts, cx));
    }

    fn style_drafts(&self) -> Vec<StyleDraft> {
        if self.editor.in_store || self.editor.original.is_none() || !self.dirty() {
            return Vec::new();
        }
        let draft = &self.editor.draft;
        let fields = (fields_without_a_number(draft).into_iter())
            .fold(self.changed_fields(), |fields, (field, _)| fields & !field);
        let edited = self.editor.row;
        let rows = if self.edits_several() {
            self.selected_rows(false)
        } else {
            edited.as_slice()
        };
        rows.iter()
            .filter_map(|&row| {
                let style = self.ui.seen_styles.get(row)?.clone();
                Some(StyleDraft {
                    row,
                    style: copy_style_changes(style, draft, fields),
                })
            })
            .collect()
    }
}

pub(crate) fn has_unapplied_changes(
    session: &Entity<DocumentSessionEntity>,
    row: usize,
    cx: &App,
) -> bool {
    cx.try_global::<WorkspaceHandle>()
        .and_then(|workspace| workspace.0.read(cx).document_of(session))
        .is_some_and(|document| {
            style_drafts(document, cx)
                .iter()
                .any(|draft| draft.row == row)
        })
}
