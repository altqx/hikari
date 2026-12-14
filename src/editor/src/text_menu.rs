use std::ops::Range;

use hikari_editor_core::EditorTextRole;
use hikari_i18n::FluentArgs;
use hikari_shell::I18nEntity;

pub const GRID_ALIGN_DISTRIBUTE_ICON_ROLE: &str = "align-distribute";
pub const PHANTOM_KEEP_START_ICON_ROLE: &str = "phantom-keep-start";
pub const PHANTOM_KEEP_END_ICON_ROLE: &str = "phantom-keep-end";

/// Standard editing action inside the text field context menu.
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum TextMenuAction {
    Undo,
    Redo,
    Cut,
    Copy,
    Paste,
    Delete,
    SelectAll,
}

/// One action row inside [`EditorContextMenuState`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct TextMenuRow {
    pub id: &'static str,
    pub action: TextMenuAction,
    pub label: String,
    pub shortcut: String,
    pub enabled: bool,
}

/// Snapshot of the edit box's right-click / Menu-key context menu.
#[derive(Debug, Clone, Default)]
pub struct EditorContextMenuState {
    pub open: bool,
    pub role: EditorTextRole,
    pub spelling_suggestions: Vec<String>,
    pub spelling_word_range_utf16: Option<Range<usize>>,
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

/// Parameters for building [`build_text_menu_rows`].
#[derive(Debug, Clone, Copy, Default)]
pub struct TextMenuCapabilities {
    pub read_only: bool,
    pub has_selection: bool,
    pub has_text: bool,
    pub can_undo: bool,
    pub can_redo: bool,
    pub can_paste: bool,
}

/// Builds the 7 standard text context menu rows (`textUndo`..`textSelectAll`).
pub fn build_text_menu_rows(i18n: &I18nEntity, cap: TextMenuCapabilities) -> Vec<TextMenuRow> {
    #[cfg(target_os = "macos")]
    let (undo_k, redo_k, cut_k, copy_k, paste_k, all_k) =
        ("Cmd+Z", "Cmd+Shift+Z", "Cmd+X", "Cmd+C", "Cmd+V", "Cmd+A");
    #[cfg(target_os = "windows")]
    let (undo_k, redo_k, cut_k, copy_k, paste_k, all_k) =
        ("Ctrl+Z", "Ctrl+Y", "Ctrl+X", "Ctrl+C", "Ctrl+V", "Ctrl+A");
    #[cfg(not(any(target_os = "macos", target_os = "windows")))]
    let (undo_k, redo_k, cut_k, copy_k, paste_k, all_k) = (
        "Ctrl+Z",
        "Ctrl+Shift+Z",
        "Ctrl+X",
        "Ctrl+C",
        "Ctrl+V",
        "Ctrl+A",
    );

    vec![
        TextMenuRow {
            id: "textUndo",
            action: TextMenuAction::Undo,
            label: i18n.get("text-menu-undo").into_owned(),
            shortcut: undo_k.to_owned(),
            enabled: !cap.read_only && cap.can_undo,
        },
        TextMenuRow {
            id: "textRedo",
            action: TextMenuAction::Redo,
            label: i18n.get("text-menu-redo").into_owned(),
            shortcut: redo_k.to_owned(),
            enabled: !cap.read_only && cap.can_redo,
        },
        TextMenuRow {
            id: "textCut",
            action: TextMenuAction::Cut,
            label: i18n.get("text-menu-cut").into_owned(),
            shortcut: cut_k.to_owned(),
            enabled: !cap.read_only && cap.has_selection,
        },
        TextMenuRow {
            id: "textCopy",
            action: TextMenuAction::Copy,
            label: i18n.get("text-menu-copy").into_owned(),
            shortcut: copy_k.to_owned(),
            enabled: cap.has_selection,
        },
        TextMenuRow {
            id: "textPaste",
            action: TextMenuAction::Paste,
            label: i18n.get("text-menu-paste").into_owned(),
            shortcut: paste_k.to_owned(),
            enabled: !cap.read_only && cap.can_paste,
        },
        TextMenuRow {
            id: "textDelete",
            action: TextMenuAction::Delete,
            label: i18n.get("text-menu-delete").into_owned(),
            shortcut: if cfg!(target_os = "macos") {
                "⌦"
            } else {
                "Del"
            }
            .to_owned(),
            enabled: !cap.read_only && cap.has_selection,
        },
        TextMenuRow {
            id: "textSelectAll",
            action: TextMenuAction::SelectAll,
            label: i18n.get("text-menu-select-all").into_owned(),
            shortcut: all_k.to_owned(),
            enabled: cap.has_text,
        },
    ]
}

/// Inline spelling suggestion popover opened on double-click of a misspelled word.
#[derive(Debug, Clone, Default)]
pub struct FixSuggestionsState {
    pub opened: bool,
    pub in_popover: bool,
    pub role: EditorTextRole,
    pub word_range_utf16: Option<Range<usize>>,
    pub rows: Vec<String>,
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
