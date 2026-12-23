use std::rc::Rc;

use gpui::{App, Global, Task};
use hikari_document::{DocumentId, LineId};
use hikari_editor_core::{ProviderHover, ProviderRow};
use hikari_seams::EditorField;

/// A place in the text of the line that is being edited.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct EditedPlace {
    pub document: DocumentId,
    pub line: LineId,
    pub field: EditorField,
    pub text: String,
    pub offset_utf16: usize,
}

/// What plugins and their language servers offer in the line editor, whose crate doesn't depend on them.
pub trait LineSuggestions {
    /// Whether typing `typed` in `field` asks for completions.
    fn completes_after(&self, typed: char, field: EditorField, cx: &App) -> bool;
    fn explains(&self, field: EditorField, cx: &App) -> bool;
    fn complete(
        &self,
        place: &EditedPlace,
        typed: Option<char>,
        cx: &mut App,
    ) -> Task<Vec<ProviderRow>>;
    fn explain(&self, place: &EditedPlace, cx: &mut App) -> Task<Option<ProviderHover>>;
}

#[derive(Clone)]
pub struct LineSuggestionsHandle(pub Rc<dyn LineSuggestions>);

impl Global for LineSuggestionsHandle {}

pub fn line_suggestions(cx: &App) -> Option<Rc<dyn LineSuggestions>> {
    let handle = cx.try_global::<LineSuggestionsHandle>()?;
    Some(Rc::clone(&handle.0))
}
