use std::ops::Range;

use gpui::{Bounds, Pixels};
use hikari_editor_core::EditorTextRole;
use hikari_shell::{I18nEntity, TextMenuRow};

use crate::fields::EditorFocusField;
use crate::grammar::GrammarFix;

#[derive(Debug, Clone, Default)]
pub struct EditorContextMenuState {
    pub open: bool,
    pub role: EditorTextRole,
    pub field: Option<EditorFocusField>,
    pub spelling_suggestions: Vec<String>,
    pub spelling_word_range_utf16: Option<Range<usize>>,
    pub grammar: Option<GrammarFix>,
    pub spelling_toggle_visible: bool,
    pub spelling_toggle_label: String,
    pub spelling_toggle_checked: bool,
    pub text_rows: Vec<TextMenuRow>,
}

impl EditorContextMenuState {
    pub fn close(&mut self) {
        self.open = false;
    }
}

/// Spelling suggestions for a double-clicked misspelt word.
#[derive(Debug, Clone)]
pub struct FixSuggestions {
    pub role: EditorTextRole,
    pub word_utf16: Range<usize>,
    pub anchor: Option<Bounds<Pixels>>,
    pub rows: Vec<String>,
    pub current: usize,
}

pub fn check_spelling_label(i18n: &I18nEntity) -> String {
    i18n.get("editor-check-spelling-as-you-type").into_owned()
}
