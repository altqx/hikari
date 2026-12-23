use std::ops::Range;

use gpui::{Bounds, Pixels};
use hikari_editor_core::EditorTextRole;
use hikari_i18n::FluentArgs;
use hikari_shell::{I18nEntity, TextMenuRow};

use crate::fields::EditorFocusField;
use crate::grammar::GrammarFix;

pub const GRID_ALIGN_DISTRIBUTE_ICON_ROLE: &str = "align-distribute";
pub const PHANTOM_KEEP_START_ICON_ROLE: &str = "phantom-keep-start";
pub const PHANTOM_KEEP_END_ICON_ROLE: &str = "phantom-keep-end";

/// Snapshot of the edit box's right-click / Menu-key context menu.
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
    pub has_installed_languages_submenu: bool,
    pub text_rows_separator_visible: bool,
    pub text_rows: Vec<TextMenuRow>,
}

impl EditorContextMenuState {
    pub fn row(&self, id: &str) -> Option<&TextMenuRow> {
        self.text_rows.iter().find(|r| r.id == id)
    }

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

/// Returns the localized label for a folded alignment menu item (e.g. `Top centre (\an8)`).
pub fn folded_alignment_label(i18n: &I18nEntity, alignment: i32) -> String {
    let tag = format!("\\an{alignment}");
    let mut args = FluentArgs::new();
    args.set("arg1", tag);
    match alignment {
        8 => i18n.format("position-top-centre", &args),
        5 => i18n.format("position-middle-centre", &args),
        _ => String::new(),
    }
}

pub fn tag_strip_more_label(i18n: &I18nEntity) -> String {
    i18n.get("workspace-more-options").into_owned()
}

pub fn add_tag_button_label(i18n: &I18nEntity) -> String {
    i18n.get("editor-add-a-tag-button").into_owned()
}

pub fn check_spelling_label(i18n: &I18nEntity) -> String {
    i18n.get("editor-check-spelling-as-you-type").into_owned()
}
