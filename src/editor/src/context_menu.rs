use gpui::{Context, Pixels, Point, Window};
use hikari_editor_core::EditorTextRole;
use hikari_i18n::{FluentArgs, I18n};
use hikari_seams::SpellWordTier;
use hikari_settings::ids;
use hikari_shell::{
    ContextMenuSpec, LiteralMenuItem, MenuItem, ServiceRegistryGlobal, show_context_menu,
};
use serde_json::{Value, json};

use crate::panel::EditorPanel;
use crate::text_menu::{EditorContextMenuState, TextMenuAction};

const SUGGESTION: &str = "editor.menu.suggestion";
const TEXT_ACTION: &str = "editor.menu.text";
const ADD_WORD: &str = "editor.menu.addWord";
const SPELLCHECK: &str = "editor.menu.spellcheck";

fn action_name(action: TextMenuAction) -> &'static str {
    match action {
        TextMenuAction::Undo => "undo",
        TextMenuAction::Redo => "redo",
        TextMenuAction::Cut => "cut",
        TextMenuAction::Copy => "copy",
        TextMenuAction::Paste => "paste",
        TextMenuAction::Delete => "delete",
        TextMenuAction::SelectAll => "selectAll",
    }
}

fn action_of(name: &str) -> Option<TextMenuAction> {
    Some(match name {
        "undo" => TextMenuAction::Undo,
        "redo" => TextMenuAction::Redo,
        "cut" => TextMenuAction::Cut,
        "copy" => TextMenuAction::Copy,
        "paste" => TextMenuAction::Paste,
        "delete" => TextMenuAction::Delete,
        "selectAll" => TextMenuAction::SelectAll,
        _ => return None,
    })
}

fn help_ftl(action: TextMenuAction) -> &'static str {
    match action {
        TextMenuAction::Undo => "text-menu-undoes-the-last-change-to",
        TextMenuAction::Redo => "text-menu-redoes-the-last-change-you",
        TextMenuAction::Cut => "text-menu-moves-the-selected-text-to",
        TextMenuAction::Copy => "text-menu-copies-the-selected-text-to",
        TextMenuAction::Paste => "text-menu-inserts-the-text-from-the",
        TextMenuAction::Delete => "text-menu-deletes-the-selected-text",
        TextMenuAction::SelectAll => "text-menu-selects-all-the-text-in",
    }
}

fn text_rows(state: &EditorContextMenuState, i18n: &I18n) -> Vec<MenuItem> {
    let mut items = Vec::new();
    for row in &state.text_rows {
        if matches!(row.action, TextMenuAction::Cut | TextMenuAction::SelectAll) {
            items.push(MenuItem::Separator);
        }
        items.push(
            LiteralMenuItem::new(TEXT_ACTION, row.label.clone())
                .args(json!({ "action": action_name(row.action) }))
                .shortcut(row.shortcut.clone())
                .help(i18n.get(help_ftl(row.action)).into_owned())
                .icon(match row.action {
                    TextMenuAction::Undo => "undo",
                    TextMenuAction::Redo => "redo",
                    TextMenuAction::Cut => "edit-cut",
                    TextMenuAction::Copy => "edit-copy",
                    TextMenuAction::Paste => "edit-paste",
                    TextMenuAction::Delete => "clear",
                    TextMenuAction::SelectAll => "select-all",
                })
                .enabled(row.enabled)
                .into(),
        );
    }
    items
}

/// The `qt-final` Line editor / Original text menu (`tests/ui/context_menus.txt`, "Line editor text").
pub fn line_editor_text_menu(
    state: &EditorContextMenuState,
    misspelled: Option<&str>,
    show_as_it_was: bool,
    i18n: &I18n,
) -> Vec<MenuItem> {
    use MenuItem as M;
    let mut items: Vec<MenuItem> = state
        .spelling_suggestions
        .iter()
        .enumerate()
        .map(|(index, word)| {
            LiteralMenuItem::new(SUGGESTION, word.clone())
                .args(json!({ "index": index }))
                .enabled(true)
                .strong()
                .into()
        })
        .collect();
    if let Some(word) = misspelled {
        let mut args = FluentArgs::new();
        args.set("arg1", word.to_owned());
        items.push(
            LiteralMenuItem::new(
                ADD_WORD,
                i18n.format("spelling-add-to-dictionary-9899acc9", &args),
            )
            .args(json!({ "word": word }))
            .icon("dictionary-add")
            .enabled(true)
            .into(),
        );
    }
    if !items.is_empty() {
        items.push(M::Separator);
    }
    items.extend(text_rows(state, i18n));
    items.extend([
        M::Separator,
        M::submenu(
            "text-line-breaks",
            "text-line-breaks",
            vec![
                M::command(
                    "GLOBAL_TEXT_INSERT_BALANCED_BREAK",
                    "hotkeys-insert-balanced-break",
                ),
                M::command("GLOBAL_TEXT_MOVE_BREAK_LEFT", "hotkeys-move-break-left"),
                M::command("GLOBAL_TEXT_MOVE_BREAK_RIGHT", "hotkeys-move-break-right"),
                M::command("GLOBAL_TEXT_REMOVE_BREAKS", "hotkeys-remove-breaks"),
                M::Separator,
                M::command(
                    "GLOBAL_TEXT_WRAP_AT_BREAKS_ONLY",
                    "hotkeys-wrap-only-at-n-q2",
                ),
            ],
        ),
        M::submenu(
            "editor-split-here",
            "editor-split-here",
            vec![
                M::command("EDITBOX_SPLIT_AT_CURSOR_ESTIMATE", "editor-estimate-times"),
                M::command("EDITBOX_SPLIT_AT_CURSOR_KEEP", "editor-keep-times"),
                M::command("EDITBOX_SPLIT_AT_CURSOR_VIDEO", "editor-at-the-video-frame"),
            ],
        ),
        M::command("EDITBOX_REVERT_LINE", "editor-revert-the-line"),
        M::command("EDITBOX_INSERT_AS_IT_WAS", "editor-insert-the-line-as-it"),
        LiteralMenuItem::new(
            "EDITBOX_SHOW_AS_IT_WAS",
            i18n.get("editor-show-the-line-as-it").into_owned(),
        )
        .checked(show_as_it_was)
        .into(),
        M::submenu(
            "text-change-case",
            "text-change-case",
            vec![
                M::command("GLOBAL_TEXT_LOWERCASE", "text-lowercase"),
                M::command("GLOBAL_TEXT_UPPERCASE", "text-uppercase"),
                M::command("GLOBAL_TEXT_TITLE_CASE", "text-title-case"),
                M::command("GLOBAL_TEXT_SENTENCE_CASE", "text-sentence-case"),
                M::Separator,
                M::command("GLOBAL_TEXT_FULL_WIDTH", "text-full-width"),
                M::command("GLOBAL_TEXT_HALF_WIDTH", "text-half-width"),
            ],
        ),
        M::command(
            "GLOBAL_SWAP_DIALOGUE_ALTERNATIVES",
            "hotkeys-swap-dialogue-alternatives",
        ),
        M::command("GLOBAL_REMOVE_TAGS", "hotkeys-remove-tags"),
        M::Separator,
        M::command(
            "GLOBAL_BLUR_AND_GLOW_LAYERS",
            "main-window-blur-and-glow-layers",
        ),
        M::submenu(
            "position-phantom",
            "position-phantom",
            vec![
                M::command(
                    "GLOBAL_PHANTOM_KEEP_START",
                    "position-keep-the-start-aligned",
                ),
                M::command("GLOBAL_PHANTOM_KEEP_END", "position-keep-the-end-aligned"),
            ],
        ),
    ]);
    if state.spelling_toggle_visible {
        items.push(M::Separator);
        items.push(
            LiteralMenuItem::new(SPELLCHECK, state.spelling_toggle_label.clone())
                .enabled(true)
                .checked(state.spelling_toggle_checked)
                .into(),
        );
    }
    items
}

fn utf16_slice(text: &str, range: std::ops::Range<usize>) -> Option<&str> {
    let mut start = None;
    let mut units = 0;
    for (byte, ch) in text.char_indices() {
        if units == range.start {
            start = Some(byte);
        }
        if units == range.end {
            return start.map(|s| &text[s..byte]);
        }
        units += ch.len_utf16();
    }
    (units == range.end)
        .then(|| start.map(|s| &text[s..]))
        .flatten()
}

impl EditorPanel {
    pub(crate) fn show_text_menu(
        &mut self,
        role: EditorTextRole,
        from_keyboard: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let input = self.input_for(role).read(cx);
        let anchor: Point<Pixels> = if from_keyboard {
            input
                .caret_bounds()
                .map_or_else(|| window.mouse_position(), |b| b.bottom_left())
        } else {
            window.mouse_position()
        };
        let state = self.context_menu().clone();
        let misspelled = state
            .spelling_word_range_utf16
            .clone()
            .and_then(|range| utf16_slice(input.content(), range))
            .map(str::to_owned);
        let items = line_editor_text_menu(
            &state,
            misspelled.as_deref(),
            self.state().show_as_it_was(),
            self.i18n_entity().read(cx).runtime(),
        );
        self.show_menu(anchor, items, window, cx);
    }

    /// Opens the `qt-final` text menu (Undo … Select all) for the focused time, number, actor
    /// or effect field at `anchor`; call it when `right_release_*_field` returns `true`.
    pub fn show_field_menu(
        &mut self,
        anchor: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.open_field_context_menu(cx);
        let items = text_rows(self.context_menu(), self.i18n_entity().read(cx).runtime());
        self.show_menu(anchor, items, window, cx);
    }

    fn show_menu(
        &mut self,
        anchor: Point<Pixels>,
        items: Vec<MenuItem>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let weak = cx.entity().downgrade();
        let spec = ContextMenuSpec::new(anchor, items).on_activate(move |id, args, window, cx| {
            weak.update(cx, |editor, cx| {
                editor.run_text_menu_row(id, args, window, cx)
            })
            .unwrap_or(false)
        });
        show_context_menu(window, cx, spec);
    }

    fn run_text_menu_row(
        &mut self,
        id: &str,
        args: &Value,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> bool {
        match id {
            SUGGESTION => {
                if let Some(index) = args.get("index").and_then(Value::as_u64) {
                    self.trigger_spelling_suggestion(index as usize, window, cx);
                }
            }
            TEXT_ACTION => {
                if let Some(action) = args
                    .get("action")
                    .and_then(Value::as_str)
                    .and_then(action_of)
                {
                    self.trigger_text_menu_action(action, window, cx);
                }
            }
            ADD_WORD => {
                if let Some(word) = args.get("word").and_then(Value::as_str)
                    && let Some(registry) = cx.try_global::<ServiceRegistryGlobal>()
                {
                    registry.spell_checker().add_word(word, SpellWordTier::User);
                    self.refresh_spelling(cx);
                }
            }
            SPELLCHECK => {
                let on = self.context_menu().spelling_toggle_checked;
                self.set_bool_setting(ids::EDITOR_SPELLCHECKER, !on, cx);
            }
            _ => return false,
        }
        true
    }
}
