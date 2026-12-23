use gpui::{Context, Pixels, Point, Window};
use hikari_editor_core::EditorTextRole;
use hikari_i18n::{FluentArgs, I18n};
use hikari_seams::SpellWordTier;
use hikari_settings::{Tier, ids};
use hikari_shell::{
    ContextMenuSpec, EDITOR_AI_SUBMENU, HotkeyWindow, LiteralMenuItem, LogNoticeRequest,
    LogSeverity, MenuContributions, MenuItem, TEXT_MENU_ROW, add_spelling_word, dictionary_tier,
    ignore_grammar_group, post_notice, remember_dictionary_tier, show_context_menu,
    text_menu_action, text_menu_items,
};
use serde_json::{Value, json};

use crate::fields::EditorFocusField;
use crate::grammar::grammar_header;
use crate::panel::EditorPanel;
use crate::text_menu::EditorContextMenuState;

const SUGGESTION: &str = "editor.menu.suggestion";
const IGNORE_RULE: &str = "editor.menu.ignoreRule";
const ADD_WORD: &str = "editor.menu.addWord";
const ADD_WORD_TO_PROJECT: &str = "editor.menu.addWordToProject";
const SPELLCHECK: &str = "editor.menu.spellcheck";

/// The rows that add `word`: with a project the dictionary used last comes first.
fn add_word_rows(word: &str, tier: Option<Tier>, i18n: &I18n) -> Vec<MenuItem> {
    let row = |command: &'static str, text: &str| -> MenuItem {
        let mut args = FluentArgs::new();
        args.set("arg1", word.to_owned());
        LiteralMenuItem::new(command, i18n.format(text, &args))
            .args(json!({ "word": word }))
            .icon("dictionary-add")
            .enabled(true)
            .into()
    };
    let project = || {
        row(
            ADD_WORD_TO_PROJECT,
            "spelling-add-to-project-dictionary-e8d39f52",
        )
    };
    let mine = || row(ADD_WORD, "spelling-add-to-my-dictionary-47a1594c");
    match tier {
        None => vec![row(ADD_WORD, "spelling-add-to-dictionary-9899acc9")],
        Some(Tier::Project) => vec![project(), mine()],
        Some(Tier::Mine) => vec![mine(), project()],
    }
}

#[derive(Clone, Copy)]
pub struct LineMenuState {
    pub shows_as_it_was: bool,
    pub can_revert: bool,
    pub has_ai_actions: bool,
}

/// The `qt-final` Line editor / Original text menu (`tests/ui/context_menus.txt`, "Line editor text").
pub fn line_editor_text_menu(
    state: &EditorContextMenuState,
    grammar_header: Option<MenuItem>,
    word: Option<&str>,
    dictionary: Option<Tier>,
    line: LineMenuState,
    i18n: &I18n,
) -> Vec<MenuItem> {
    use MenuItem as M;
    let mut items: Vec<MenuItem> = grammar_header.into_iter().collect();
    items.extend(
        state
            .spelling_suggestions
            .iter()
            .enumerate()
            .map(|(index, word)| {
                MenuItem::from(
                    LiteralMenuItem::new(SUGGESTION, word.clone())
                        .args(json!({ "index": index }))
                        .enabled(true)
                        .strong(),
                )
            }),
    );
    if let Some(fix) = &state.grammar {
        let mut args = FluentArgs::new();
        args.set("arg1", fix.mark.group_name.clone());
        items.push(M::Separator);
        items.push(
            LiteralMenuItem::new(
                IGNORE_RULE,
                i18n.get("spelling-ignore-this-rule").into_owned(),
            )
            .args(json!({ "group": fix.mark.group }))
            .detail(i18n.format("spelling-turns-off", &args))
            .icon("hide")
            .enabled(true)
            .into(),
        );
    }
    if let Some(word) = word {
        items.extend(add_word_rows(word, dictionary, i18n));
    }
    if !items.is_empty() {
        items.push(M::Separator);
    }
    items.extend(text_menu_items(&state.text_rows));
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
        LiteralMenuItem::new(
            "EDITBOX_REVERT_LINE",
            i18n.get("editor-revert-the-line").into_owned(),
        )
        .enabled(line.can_revert)
        .gesture(HotkeyWindow::Editor, false)
        .into(),
        M::command("EDITBOX_INSERT_AS_IT_WAS", "editor-insert-the-line-as-it"),
        LiteralMenuItem::new(
            "EDITBOX_SHOW_AS_IT_WAS",
            i18n.get("editor-show-the-line-as-it").into_owned(),
        )
        .checked(line.shows_as_it_was)
        .gesture(HotkeyWindow::Editor, false)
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
            "hotkeys-blur-and-glow-layers",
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
        M::Separator,
    ]);
    if line.has_ai_actions {
        items.push(M::submenu(
            EDITOR_AI_SUBMENU,
            "inline-ai-ai-actions",
            vec![M::command("GLOBAL_AI_ACTIONS", "inline-ai-ai-actions")],
        ));
    }
    if state.spelling_toggle_visible {
        items.push(M::Separator);
        items.push(
            LiteralMenuItem::new(SPELLCHECK, state.spelling_toggle_label.clone())
                .enabled(true)
                .checked(state.spelling_toggle_checked)
                .icon("spellchecker")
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
        self.offer_text_to_ai(cx);
        let input = self.input_for(role).read(cx);
        let anchor: Point<Pixels> = if from_keyboard {
            input
                .caret_bounds()
                .map_or_else(|| window.mouse_position(), |b| b.bottom_left())
        } else {
            window.mouse_position()
        };
        let state = self.context_menu().clone();
        let word = match &state.grammar {
            Some(fix) => fix.mark.word.then(|| fix.mark.text.clone()),
            None => state
                .spelling_word_range_utf16
                .clone()
                .and_then(|range| utf16_slice(input.content(), range))
                .map(str::to_owned),
        };
        let header = state
            .grammar
            .as_ref()
            .map(|fix| grammar_header(&fix.mark, cx));
        let mut items = line_editor_text_menu(
            &state,
            header,
            word.as_deref(),
            dictionary_tier(self.settings_window, cx),
            LineMenuState {
                shows_as_it_was: self.state().show_as_it_was(),
                can_revert: self.state().editable() && self.state().changed_since_active(),
                has_ai_actions: role == EditorTextRole::Original && self.state().has_line(),
            },
            self.i18n_entity().read(cx).runtime(),
        );
        items.extend(MenuContributions::rows("lineEditor.context", cx));
        self.show_menu(anchor, items, window, cx);
    }

    /// Opens the text menu (Undo … Select all) of the time, number, actor or effect field `field`.
    pub(crate) fn show_field_menu(
        &mut self,
        field: EditorFocusField,
        anchor: Point<Pixels>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.open_field_context_menu(field, cx) {
            let items = text_menu_items(&self.context_menu().text_rows);
            self.show_menu(anchor, items, window, cx);
        }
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

    fn add_word(&mut self, word: &str, tier: Tier, cx: &mut Context<Self>) {
        let list = match tier {
            Tier::Project => SpellWordTier::Project,
            Tier::Mine => SpellWordTier::User,
        };
        if !add_spelling_word(self.settings_window, word, list, cx) {
            let mut args = FluentArgs::new();
            args.set("arg1", word.to_owned());
            let i18n = self.i18n_entity().read(cx).runtime();
            let notice = LogNoticeRequest::new(
                LogSeverity::Error,
                i18n.get("editor-add-word-to-dictionary"),
                i18n.format("editor-was-not-added-to-the", &args),
            );
            post_notice(cx, notice);
            return;
        }
        if dictionary_tier(self.settings_window, cx).is_some_and(|saved| saved != tier) {
            remember_dictionary_tier(tier, cx);
        }
        self.refresh_spelling(cx);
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
            TEXT_MENU_ROW => {
                if let Some(action) = text_menu_action(args) {
                    self.trigger_text_menu_action(action, window, cx);
                }
            }
            ADD_WORD | ADD_WORD_TO_PROJECT => {
                if let Some(word) = args.get("word").and_then(Value::as_str) {
                    let tier = if id == ADD_WORD_TO_PROJECT {
                        Tier::Project
                    } else {
                        Tier::Mine
                    };
                    self.add_word(word, tier, cx);
                }
            }
            IGNORE_RULE => {
                if let Some(group) = args.get("group").and_then(Value::as_u64) {
                    ignore_grammar_group(group as usize, cx);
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
