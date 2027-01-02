use std::collections::HashMap;

use gpui::{App, AppContext as _, Context, Entity, EntityId, EventEmitter, Global};
use hikari_document::{DocumentId, SubtitleDocument};
use hikari_subtitle::{StyleSlot, StyleValues, decode_styles, style_raw_fields};

use crate::typed_document::shows_typing;

/// A Style of a Document as it is being edited, before it is applied.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct StyleDraft {
    /// Its place in the Document's Styles.
    pub row: usize,
    /// The edited values, under the name the Document has for the Style.
    pub style: StyleValues,
}

/// Other Styles of `document` are being edited, or they look different now.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct StyleDraftsChanged {
    pub document: DocumentId,
}

#[derive(Default)]
pub struct StyleDrafts(HashMap<DocumentId, (EntityId, Vec<StyleDraft>)>);

struct StyleDraftsGlobal(Entity<StyleDrafts>);

impl Global for StyleDraftsGlobal {}

impl EventEmitter<StyleDraftsChanged> for StyleDrafts {}

impl StyleDrafts {
    pub fn global(cx: &mut App) -> Entity<Self> {
        if let Some(drafts) = cx.try_global::<StyleDraftsGlobal>() {
            return drafts.0.clone();
        }
        let drafts = cx.new(|_| Self::default());
        cx.set_global(StyleDraftsGlobal(drafts.clone()));
        drafts
    }

    /// Replaces everything `editor` is editing. Another editor's drafts stay.
    pub fn publish(
        &mut self,
        editor: EntityId,
        drafts: Option<(DocumentId, Vec<StyleDraft>)>,
        cx: &mut Context<Self>,
    ) {
        let (document, drafts) = drafts.unzip();
        let left: Vec<DocumentId> = (self.0.iter())
            .filter(|(id, (owner, _))| *owner == editor && Some(**id) != document)
            .map(|(id, _)| *id)
            .collect();
        for document in left {
            self.0.remove(&document);
            cx.emit(StyleDraftsChanged { document });
            cx.notify();
        }
        let Some((document, drafts)) = document.zip(drafts) else {
            return;
        };
        let next = (editor, drafts);
        if self.0.get(&document) != Some(&next) {
            self.0.insert(document, next);
            cx.emit(StyleDraftsChanged { document });
            cx.notify();
        }
    }
}

/// The Styles of `document` with changes that aren't applied yet.
pub fn style_drafts(document: DocumentId, cx: &App) -> &[StyleDraft] {
    cx.try_global::<StyleDraftsGlobal>()
        .and_then(|drafts| drafts.0.read(cx).0.get(&document))
        .map_or(&[], |(_, drafts)| drafts)
}

/// `shown` with the Styles of `document` as they are being edited, while the picture follows the
/// typing.
pub fn with_style_drafts(document: DocumentId, shown: &mut SubtitleDocument, cx: &App) {
    let drafts = style_drafts(document, cx);
    if drafts.is_empty() || !shows_typing(cx) {
        return;
    }
    let styles = decode_styles(shown);
    let mut slots: Vec<StyleSlot> = (0..styles.len())
        .map(|row| StyleSlot {
            from: Some(row),
            fields: None,
        })
        .collect();
    for draft in drafts {
        if (styles.get(draft.row)).is_some_and(|style| style.name == draft.style.name) {
            slots[draft.row].fields = Some(style_raw_fields(&draft.style));
        }
    }
    shown.rearrange_styles(&slots);
}
